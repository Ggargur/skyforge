//! Who comes near: an actor whose AI data has "Aggro Radius Behavior"
//! minds a neutral or an enemy by three radii, whatever its `Aggression`
//! (CK wiki "AI Data Tab", <https://ck.uesp.net/wiki/AI_Data_Tab>): within
//! Warn it stops what it was doing and warns until the one that came
//! leaves; within Warn/Attack it warns and attacks if that one stays a few
//! seconds; within Attack it just attacks. A cowardly one (confidence 0)
//! never fights: where another would attack, or would after a while, it
//! runs. Its package may forbid all this (the "Aggro Radius Behavior"
//! interrupt flag, CK wiki "Package Flags").
//!
//! Only the player comes near here, once detected ([`detection`]).
//!
//! The warning is the idle the tree picks under `ActionIdleWarn` for the
//! actor's graph (humans have none: they stand and face the one coming).
//! Nothing of this is saved: after a load it starts over from what the
//! actor senses.
//!
//! TODO(unverified): that the "few seconds" are `fWarningTimer` (5), that
//! they start over once the one coming steps out of Warn/Attack, how often
//! a warning is played again, how far one that runs goes past the radius
//! ([`super::FLEE_DISTANCE`] here), and that a package without the flag
//! keeps the actor from all of it.
//!
//! [`detection`]: super::detection

use sky_records::actors::AiData;

/// Seconds between two warnings of an actor. TODO(unverified).
pub const WARN_AGAIN: f32 = 5.0;

/// The ways a flight is tried, off straight away from the one coming
/// (radians): the next when the navmesh has no way there.
const WAYS: [f32; 5] = [0.0, 0.8, -0.8, 1.6, -1.6];
/// Seconds a way has to show itself before the next is tried.
const WAY_TIME: f32 = 0.5;

/// An actor's aggro radii (`AIDT`), 0 for one it has not.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Radii {
    pub warn: f32,
    pub warn_attack: f32,
    pub attack: f32,
}

impl Radii {
    /// The radii of `ai`; None without the behaviour or any radius.
    pub fn of(ai: &AiData) -> Option<Radii> {
        let radii = Radii {
            warn: ai.warn as f32,
            warn_attack: ai.warn_attack as f32,
            attack: ai.attack as f32,
        };
        (ai.aggro_radius_behavior && radii.widest() > 0.0).then_some(radii)
    }

    fn widest(&self) -> f32 {
        self.warn.max(self.warn_attack).max(self.attack)
    }
}

/// What an actor is doing about one that came near.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Minding {
    #[default]
    Nothing,
    Warning,
    Fleeing,
}

/// What it does this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Nothing,
    /// It faces the one that came; `play`: its warning starts (again).
    Warn {
        play: bool,
    },
    Flee,
    Attack,
}

/// One actor's mind about who comes near.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Comer {
    pub minding: Minding,
    /// Seconds the one coming has stayed within Warn/Attack.
    stayed: f32,
    /// Seconds to the next warning.
    again: f32,
    /// The way it runs ([`WAYS`]), and the seconds it has tried it.
    way: usize,
    tried: f32,
}

impl Comer {
    /// `distance` away, the one coming; `detected` counts only to start
    /// (one running or turning away keeps minding what it knows of).
    pub fn react(
        &mut self,
        radii: Radii,
        coward: bool,
        detected: bool,
        distance: f32,
        patience: f32,
        dt: f32,
    ) -> Act {
        let within = |r: f32| r > 0.0 && distance <= r;
        if self.minding == Minding::Nothing && !detected {
            return self.leave();
        }
        let close = within(radii.attack);
        let threat = close || within(radii.warn_attack);
        if coward {
            let still = self.minding == Minding::Fleeing
                && distance <= radii.warn_attack.max(radii.attack) + super::FLEE_DISTANCE;
            if threat || still {
                self.minding = Minding::Fleeing;
                return Act::Flee;
            }
        } else if close {
            self.leave();
            return Act::Attack;
        }
        if !threat && !within(radii.warn) {
            return self.leave();
        }
        if threat && !coward {
            self.stayed += dt;
            if self.stayed >= patience {
                self.leave();
                return Act::Attack;
            }
        } else {
            self.stayed = 0.0;
        }
        if self.minding != Minding::Warning {
            self.minding = Minding::Warning;
            self.again = 0.0;
        }
        self.again -= dt;
        let play = self.again <= 0.0;
        if play {
            self.again = WARN_AGAIN;
        }
        Act::Warn { play }
    }

    /// How far off straight away it runs; `stopped`: its run got nowhere.
    pub fn way(&mut self, stopped: bool, dt: f32) -> f32 {
        self.tried += dt;
        if stopped && self.tried >= WAY_TIME {
            (self.way, self.tried) = ((self.way + 1) % WAYS.len(), 0.0);
        }
        WAYS[self.way]
    }

    /// Forgets the one that came.
    pub fn leave(&mut self) -> Act {
        *self = Comer::default();
        Act::Nothing
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `EncBear`'s.
    const BEAR: Radii = Radii {
        warn: 2500.0,
        warn_attack: 2000.0,
        attack: 1500.0,
    };
    /// `EncDeer`'s.
    const DEER: Radii = Radii {
        warn: 0.0,
        warn_attack: 0.0,
        attack: 1500.0,
    };

    fn at(c: &mut Comer, radii: Radii, coward: bool, distance: f32) -> Act {
        c.react(radii, coward, true, distance, 5.0, 1.0)
    }

    #[test]
    fn it_warns_then_attacks_one_that_stays() {
        let mut c = Comer::default();
        assert_eq!(at(&mut c, BEAR, false, 3000.0), Act::Nothing);
        assert_eq!(at(&mut c, BEAR, false, 2400.0), Act::Warn { play: true });
        for _ in 0..20 {
            assert!(matches!(at(&mut c, BEAR, false, 2400.0), Act::Warn { .. }));
        }
        for _ in 0..4 {
            assert!(matches!(at(&mut c, BEAR, false, 1800.0), Act::Warn { .. }));
        }
        assert_eq!(at(&mut c, BEAR, false, 1800.0), Act::Attack);
        assert_eq!(at(&mut c, BEAR, false, 1400.0), Act::Attack);
    }

    #[test]
    fn stepping_back_starts_the_wait_over() {
        let mut c = Comer::default();
        for _ in 0..4 {
            at(&mut c, BEAR, false, 1800.0);
        }
        at(&mut c, BEAR, false, 2200.0);
        for _ in 0..4 {
            assert!(matches!(at(&mut c, BEAR, false, 1800.0), Act::Warn { .. }));
        }
        assert_eq!(at(&mut c, BEAR, false, 2600.0), Act::Nothing);
        assert_eq!(c, Comer::default());
    }

    #[test]
    fn a_warning_is_played_again_now_and_then() {
        let mut c = Comer::default();
        let plays = (0..11)
            .filter(|_| at(&mut c, BEAR, false, 2400.0) == Act::Warn { play: true })
            .count();
        assert_eq!(plays, 3);
    }

    #[test]
    fn the_cowardly_run_until_well_away() {
        let mut c = Comer::default();
        assert_eq!(at(&mut c, DEER, true, 1600.0), Act::Nothing);
        assert_eq!(at(&mut c, DEER, true, 1400.0), Act::Flee);
        assert_eq!(at(&mut c, DEER, true, 2900.0), Act::Flee);
        assert_eq!(at(&mut c, DEER, true, 3100.0), Act::Nothing);
        assert_eq!(at(&mut c, DEER, true, 1600.0), Act::Nothing);
    }

    #[test]
    fn one_not_detected_is_not_minded() {
        let mut c = Comer::default();
        assert_eq!(c.react(BEAR, false, false, 100.0, 5.0, 1.0), Act::Nothing);
        assert_eq!(at(&mut c, BEAR, false, 2400.0), Act::Warn { play: true });
        let lost = c.react(BEAR, false, false, 2400.0, 5.0, 1.0);
        assert_eq!(lost, Act::Warn { play: false });
    }

    #[test]
    fn a_way_that_gets_nowhere_is_left_for_the_next() {
        let mut c = Comer::default();
        assert_eq!(c.way(false, 1.0), 0.0);
        assert_eq!(c.way(true, 0.1), 0.8);
        assert_eq!(c.way(true, 0.1), 0.8);
        assert_eq!(c.way(true, 0.5), -0.8);
        assert_eq!(c.way(false, 9.0), -0.8);
    }

    #[test]
    fn hostile_numbers_neither_panic_nor_attack() {
        for d in [f32::NAN, f32::INFINITY, 1e30] {
            let mut c = Comer::default();
            assert_eq!(at(&mut c, BEAR, false, d), Act::Nothing);
        }
        let none = AiData {
            aggro_radius_behavior: true,
            ..AiData::default()
        };
        assert_eq!(Radii::of(&none), None);
    }
}
