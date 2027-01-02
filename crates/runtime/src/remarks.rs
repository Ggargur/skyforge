//! Remarks on what the player does (#516): someone near, calm and not in a
//! fight, comments. The CK wiki ("Misc Tab",
//! <https://ck.uesp.net/wiki/Misc_Tab>) says what each subtype is said for:
//!
//! | subtype | said when the player | responses in the masters |
//! |---|---|---|
//! | `PCSH` | shouts near | 46 |
//! | `ACAC` | bumps into the actor | 28 |
//! | `PIRN` | aims at it with a drawn bow | 21 |
//! | `SWMW` | swings a melee weapon outside combat | 8 |
//! | `FIWE` | shoots a bow outside combat | 5 |
//!
//! The package flag "Reaction to player actions" gates them ("Package
//! Flags", <https://ck.uesp.net/wiki/Package_Flags>). After one, none for
//! `fCommentOnPlayerActionsTimer` seconds (20 in the masters).
//! TODO(unverified): that the setting is one wait for everyone and every
//! deed; who of several says it (here the nearest with a line); how near
//! one must be ([`crate::ambient::IDLE_RANGE`]); that it must see the
//! player (a shout is heard without); and what counts as a bump: here an
//! actor that stood its ground and is [`BUMP_RANGE`] from the player,
//! which it was not at the look before. `IsSmallBump`, which most `ACAC`
//! lines ask, is always true, as no bump here staggers anyone.

use sky_loadorder::GlobalFormId;
use sky_records::dialogue::{
    SUBTYPE_BUMP, SUBTYPE_DRAWN_BOW, SUBTYPE_PLAYER_SHOUT, SUBTYPE_SHOOT_BOW, SUBTYPE_SWING,
};
use sky_records::package::interrupt;

use crate::ambient::{IDLE_RANGE, Mood, Nearby};
use crate::natives::lock;
use crate::state::State;

/// Feet to feet, game units: two bodies touching (the player's radius is
/// 22 here).
pub const BUMP_RANGE: f32 = 50.0;
/// Actors asked for a line, at most, for one deed.
const ASKED: usize = 4;
/// `fCommentOnPlayerActionsTimer`, vanilla.
const WAIT: f32 = 20.0;

/// What the player did that may be remarked on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deed {
    Swing,
    Shoot,
    Shout,
    /// A drawn bow points at this one.
    Aim(GlobalFormId),
    /// The player walked into this one.
    Bump(GlobalFormId),
}

/// Who the player just walked into, between two looks.
pub(crate) fn bumped(before: &[Nearby], now: &[Nearby]) -> Option<GlobalFormId> {
    let came = |n: &&Nearby| {
        n.distance <= BUMP_RANGE
            && before.iter().any(|b| {
                let stood = (0..3).all(|i| (b.at[i] - n.at[i]).abs() < 5.0);
                b.actor == n.actor && b.distance > BUMP_RANGE && stood
            })
    };
    now.iter().find(came).map(|n| n.actor)
}

impl State {
    pub(crate) fn remark_on(&mut self, deed: Deed) {
        if self.ambient.barks.remark_wait > 0.0 {
            return;
        }
        let (subtype, only, sight) = match deed {
            Deed::Swing => (SUBTYPE_SWING, None, true),
            Deed::Shoot => (SUBTYPE_SHOOT_BOW, None, true),
            Deed::Shout => (SUBTYPE_PLAYER_SHOUT, None, false),
            Deed::Aim(a) => (SUBTYPE_DRAWN_BOW, Some(a), true),
            Deed::Bump(a) => (SUBTYPE_BUMP, Some(a), false),
        };
        // Not in a fight: CK wiki "Misc Tab".
        if self.ambient.near.iter().any(|n| n.mood == Mood::Combat) {
            return;
        }
        let near: Vec<GlobalFormId> = self
            .ambient
            .near
            .iter()
            .filter(|n| {
                n.mood == Mood::Calm
                    && n.distance <= IDLE_RANGE
                    && (!sight || n.sees_player)
                    && only.is_none_or(|a| a == n.actor)
            })
            .map(|n| n.actor)
            .take(ASKED)
            .collect();
        for actor in near {
            // Chosen once: most bump lines ask `GetRandomPercent`, and each
            // look for a valid one rolls again.
            if self.package_allows(actor, interrupt::REACT_TO_PLAYER)
                && self.may_bark(actor, false)
                && let Some((topic, info)) = self.subtype_info(subtype, actor, None)
                && self.queue_bark(actor, topic, Some(info), false)
            {
                let wait = self.world_float("fCommentOnPlayerActionsTimer", WAIT);
                self.ambient.barks.remark_wait = wait;
                return;
            }
        }
    }

    fn world_float(&self, name: &str, default: f32) -> f32 {
        sky_world::settings::float_settings(&self.world, &[name])[0]
            .filter(|v| v.is_finite() && *v >= 0.0)
            .unwrap_or(default)
    }
}

impl crate::Runtime {
    /// The player did `deed`: someone near may say something of it.
    pub fn remark_on_player(&self, deed: Deed) {
        lock(&self.shared).remark_on(deed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bump_is_coming_against_one_that_stood_still() {
        let n = |distance: f32, x: f32| Nearby {
            actor: GlobalFormId::new(0, 1),
            distance,
            sees_player: false,
            mood: Mood::Calm,
            at: [x, 0.0, 0.0],
            overrides: Default::default(),
        };
        let a = Some(GlobalFormId::new(0, 1));
        assert_eq!(bumped(&[n(90.0, 0.0)], &[n(40.0, 0.0)]), a);
        // Still against it; it walked into the player; not known before.
        assert_eq!(bumped(&[n(40.0, 0.0)], &[n(40.0, 0.0)]), None);
        assert_eq!(bumped(&[n(90.0, 60.0)], &[n(40.0, 10.0)]), None);
        assert_eq!(bumped(&[], &[n(40.0, 0.0)]), None);
        assert_eq!(bumped(&[n(90.0, 0.0)], &[n(f32::NAN, 0.0)]), None);
    }
}
