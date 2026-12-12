//! Bleedout: an essential actor (or a protected one that anybody but the
//! player brought down) does not die at 0 health but goes down, and gets
//! up again once it has some health back.
//!
//! # Model (CK wiki `Actor.psc`, `ActorBase.psc`, UESP "Skyrim:Essential")
//!
//! - **Going down.** Health at 0 that would kill an actor the `Kill` path
//!   spares (`Kill` on an essential or protected actor) puts it down, health
//!   held at 0; so does a script's `Kill` on it. Its scripts get
//!   `OnEnterBleedout`, its graph `bleedOutStart`, and it leaves combat.
//! - **Recovering.** Down, it regains [`BleedoutRules::recover_rate`]
//!   (`fBleedoutRecover`) of its maximum health a second, or its own rate
//!   when that is faster, whether it fights or not.
//! - **Getting up.** It gets up once its health share reaches its
//!   threshold ([`get_up_share`]) and it has been down at least
//!   [`BleedoutRules::min_time`] (`fBleedoutMin`, 5 s). The threshold is
//!   the `ACBS` bleedout override when its flag is set (as a percentage),
//!   else its class's `Bleedout Default`, else `fBleedoutDefault` (0.15).
//!   Its graph gets `bleedOutStop`.
//! - **No recovery.** `SetNoBleedoutRecovery(true)` keeps it down and
//!   stops the regeneration until it is cleared (`GetNoBleedoutRecovery`
//!   reads it). A dead or resurrected actor is not down.
//!
//! TODO(unverified): how `fBleedoutRecover`, `fBleedoutMin` and the
//! threshold combine is inferred from their names and vanilla values
//! (0.05, 5, 0.15); `fBleedoutRate` (15) and `fEssentialDeathTime` (20)
//! are not used, and the override's unit (a percentage) is a guess: in
//! the vanilla masters only four bases set it, to 50. The time down is
//! not saved: a load starts it again.

/// The game settings bleedout follows (the vanilla values by default).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BleedoutRules {
    /// `fBleedoutDefault`: health share to get up at when neither the
    /// base nor its class says.
    pub default_share: f32,
    /// `fBleedoutRecover`: health share regained a second while down.
    pub recover_rate: f32,
    /// `fBleedoutMin`: seconds an actor stays down at least.
    pub min_time: f32,
}

impl Default for BleedoutRules {
    fn default() -> Self {
        BleedoutRules {
            default_share: 0.15,
            recover_rate: 0.05,
            min_time: 5.0,
        }
    }
}

/// `ACBS` flag: the base's bleedout override (its `ACBS` field) is the
/// health it gets up at.
pub const ACBS_BLEEDOUT_OVERRIDE: u32 = 0x0004_0000;

/// The class's or the base's own threshold: the override when its flag
/// is set (a percentage, 0 meaning none), else the class's `Bleedout
/// Default`. 0 when neither says (the rules' default then applies).
pub fn own_share(acbs_flags: u32, acbs_override: u16, class_default: f32) -> f32 {
    if acbs_flags & ACBS_BLEEDOUT_OVERRIDE != 0 && acbs_override > 0 {
        (f32::from(acbs_override) / 100.0).min(1.0)
    } else {
        class_default
    }
}

/// The health share an actor gets up at: its own (from [`own_share`])
/// when it has one, else the rules' default.
pub fn get_up_share(rules: &BleedoutRules, own: f32) -> f32 {
    let s = if own > 0.0 && own.is_finite() {
        own
    } else {
        rules.default_share
    };
    s.clamp(0.0, 1.0)
}

/// Health share a second a downed actor regains: its own rate or the
/// rules' recovery, whichever is faster; nothing while held down.
pub fn regen_rate(rules: &BleedoutRules, own_rate: f32, no_recovery: bool) -> f32 {
    if no_recovery {
        0.0
    } else {
        own_rate.max(rules.recover_rate).max(0.0)
    }
}

/// Whether a downed actor gets up: it has been down long enough, is not
/// held down, and has its share of health back.
pub fn gets_up(
    rules: &BleedoutRules,
    time_down: f32,
    no_recovery: bool,
    health_share: f32,
    get_up: f32,
) -> bool {
    !no_recovery && time_down >= rules.min_time && health_share >= get_up
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: BleedoutRules = BleedoutRules {
        default_share: 0.15,
        recover_rate: 0.05,
        min_time: 5.0,
    };

    #[test]
    fn the_threshold_is_the_override_then_the_class_then_the_setting() {
        // No override flag: the class's Bleedout Default.
        assert_eq!(get_up_share(&R, own_share(0, 50, 0.3)), 0.3);
        // The flag with a value: the value as a percentage.
        assert_eq!(
            get_up_share(&R, own_share(ACBS_BLEEDOUT_OVERRIDE, 50, 0.3)),
            0.5
        );
        // The flag at 0 (the vanilla summons): the class's.
        assert_eq!(
            get_up_share(&R, own_share(ACBS_BLEEDOUT_OVERRIDE, 0, 0.3)),
            0.3
        );
        // Neither: fBleedoutDefault.
        assert_eq!(get_up_share(&R, own_share(0, 0, 0.0)), 0.15);
        // Never more than all of it.
        assert_eq!(
            get_up_share(&R, own_share(ACBS_BLEEDOUT_OVERRIDE, 500, 0.0)),
            1.0
        );
        assert_eq!(get_up_share(&R, f32::NAN), 0.15);
    }

    #[test]
    fn down_it_recovers_at_the_faster_rate_unless_held() {
        assert_eq!(regen_rate(&R, 0.007, false), 0.05);
        assert_eq!(regen_rate(&R, 0.2, false), 0.2);
        assert_eq!(regen_rate(&R, 0.2, true), 0.0);
    }

    #[test]
    fn it_gets_up_after_the_minimum_time_with_its_share_back() {
        // Health back, but not down long enough.
        assert!(!gets_up(&R, 4.9, false, 0.2, 0.15));
        // Long enough, not enough health.
        assert!(!gets_up(&R, 6.0, false, 0.1, 0.15));
        assert!(gets_up(&R, 5.0, false, 0.15, 0.15));
        // Held down by a script.
        assert!(!gets_up(&R, 60.0, true, 1.0, 0.15));
    }

    /// From 0 health at the vanilla rates an NPC is down for 5 s (the
    /// minimum: 0.05 a second reaches 0.15 in 3 s).
    #[test]
    fn a_vanilla_npc_stays_down_five_seconds() {
        let (mut share, mut t) = (0.0f32, 0.0f32);
        let get_up = get_up_share(&R, 0.0);
        let dt = 0.1;
        while !gets_up(&R, t, false, share, get_up) {
            share = (share + regen_rate(&R, 0.0, false) * dt).min(1.0);
            t += dt;
            assert!(t < 60.0);
        }
        assert!((t - 5.0).abs() < 0.11, "{t}");
    }
}
