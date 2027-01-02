//! Ambient lines: the hellos, idle comments and combat barks actors say on
//! their own near the player.
//!
//! The host lists the actors around the player a few times a second
//! ([`Nearby`], [`crate::Runtime::ambient_update`]); each gets its own
//! timers here, and when one runs out the actor says a response of the
//! matching dialogue subtype through the same path as a script's `Say`
//! ([`crate::Runtime::take_say_requests`]): voiced where it stands, with
//! the subtitle, its lip movements and its response fragments. Nothing is
//! said while the player talks to someone.
//!
//! | what | subtype | when |
//! |---|---|---|
//! | hello | `HELO` | a calm actor that sees the player comes within [`HELLO_RANGE`]; again once the player has been away `fAIGreetingTimer` seconds |
//! | idle comment | `IDLE` | a calm actor within [`IDLE_RANGE`], every `fIdleChatterCommentTimer` to `fIdleChatterCommentTimerMax` seconds |
//! | to combat | `NOTC` | an actor starts fighting |
//! | back to normal | `COTN` | it stops |
//! | attack | `ATCK` | while fighting, every `fCombatDialogueAttackMinElapsedTime` to `...Max...` seconds |
//! | taunt | `TAUT` | while fighting, every `fCombatDialogueTauntMinElapsedTime` to `...Max...` seconds |
//! | normal to alert | `NOTA` | an enemy of the player starts to notice it and does not fight yet |
//! | alert idle | `ALIL` | while alert, every `fCombatDetectionDialogueIdleMinElapsedTime` to `...Max...` seconds |
//! | alert to combat | `ALTC` | the alert actor starts to fight the player |
//! | alert to normal | `ALTN` | it stops noticing the player |
//! | combat to lost | `COLO` | an actor fighting the player no longer senses it |
//! | lost idle | `LOIL` | while it fights what it does not sense, on the alert timers |
//! | lost to combat | `LOTC` | it senses the player again |
//! | lost to normal | `LOTN` | it gives up |
//!
//! # What the package allows
//!
//! A package's interrupt flags (`PKDT`; CK wiki "Package Flags",
//! <https://ck.uesp.net/wiki/Package_Flags>) say what its actor may do on
//! its own, and the running procedure's override wins over them (the same
//! page; [`Nearby::overrides`]):
//!
//! | flag | gates |
//! |---|---|
//! | Hellos to player | the hello |
//! | Allow Idle Chatter | the idle comment |
//! | Random conversations | both actors of an `ADIA` event ([`crate::story`]) |
//! | Friendly fire comments | the `HIT_` line for a friend's blow ([`crate::barks`]) |
//! | World Interactions | `GetAllowWorldInteractions` |
//!
//! The other lines ask no flag. A flag that goes off stops the next line,
//! not one being said. Nothing held back is said when it comes on again:
//! the player's arrival is over with (the next hello comes after it has
//! been away), and an idle timer that ran out starts again.
//! TODO(unverified): no page says what becomes of a held line, nor what an
//! actor with no package may do; here it greets and chatters.
//!
//! The detection states are the host's ([`Mood`]): `Alert` is one that
//! would fight the player on sight, that light, noise or sight give
//! something to notice and that has not detected it yet; `Lost` is an
//! actor that fights the player and has not sensed it for a few seconds.
//! TODO(unverified): the original's alert and lost states are not
//! documented; these follow detection and the combat target. A
//! line for a change into combat falls back to `NOTC` when the voice has
//! no `ALTC` or `LOTC` response; the changes between calm and alert are
//! said at most once every `fCombatDetectionDialogueIdleMinElapsedTime`
//! seconds by an actor (the meter flickers at the edge).
//!
//! The timers are the game settings the masters set (read once from the
//! load order; the vanilla values are the defaults: 5; 10 and 20; 5 and
//! 10; 10 and 30). The CK wiki names the subtypes and the settings'
//! words; it gives no numbers. TODO(unverified): what each setting
//! counts (seconds are assumed), [`HELLO_RANGE`] and [`IDLE_RANGE`]
//! (`fAIMinGreetingDistance`, the setting of the older games, is not in
//! the masters), and that a greeting is said once until the player has
//! been away. The barks of events (hit, block, death, what a
//! witness says of a crime) are in [`crate::barks`].
//!
//! Timers and who has greeted are per session: they are not saved, a
//! load starts them over, and an actor that is not listed any more (it
//! left, or the player changed space) loses them.

use std::collections::{BTreeMap, BTreeSet};

use sky_loadorder::GlobalFormId;
use sky_records::package::{InterruptOverride, interrupt};
use sky_records::{Pack, RecordView};

use sky_records::dialogue::{
    SUBTYPE_ALERT_IDLE, SUBTYPE_ALERT_TO_COMBAT, SUBTYPE_ALERT_TO_NORMAL, SUBTYPE_ATTACK,
    SUBTYPE_BACK_TO_NORMAL, SUBTYPE_COMBAT_TO_LOST, SUBTYPE_HELLO, SUBTYPE_IDLE, SUBTYPE_LOST_IDLE,
    SUBTYPE_LOST_TO_COMBAT, SUBTYPE_LOST_TO_NORMAL, SUBTYPE_NORMAL_TO_ALERT, SUBTYPE_TAUNT,
    SUBTYPE_TO_COMBAT,
};

use crate::dialogue::SayFor;
use crate::state::State;

/// How near the player a calm actor that sees it says hello (game units).
/// TODO(unverified): the original's distance.
pub const HELLO_RANGE: f32 = 300.0;
/// How near the player an actor says its idle comments.
/// TODO(unverified): the original's distance (`fAISocialRadiusToTriggerConversation`
/// is 500 and is the nearest setting).
pub const IDLE_RANGE: f32 = 500.0;
/// Actors given timers at once; the nearest ones are listed first.
pub const MAX_ACTORS: usize = 64;
/// Ambient lines said at once.
pub const MAX_LINES: usize = 3;

/// What an actor is doing, as far as its barks go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mood {
    Calm,
    /// One that would fight the player, is noticing it and has not
    /// detected it yet.
    Alert,
    /// Fighting the player, and sensing it.
    Combat,
    /// Fighting the player and no longer sensing it.
    Lost,
}

/// What an actor says as its mood goes from `from` to `to`.
pub fn change_line(from: Mood, to: Mood) -> Option<[u8; 4]> {
    use Mood::{Alert, Calm, Combat, Lost};
    Some(match (from, to) {
        (Calm, Combat) => SUBTYPE_TO_COMBAT,
        (Calm, Alert) => SUBTYPE_NORMAL_TO_ALERT,
        (Alert, Combat) => SUBTYPE_ALERT_TO_COMBAT,
        (Alert, Calm) => SUBTYPE_ALERT_TO_NORMAL,
        (Combat, Calm) => SUBTYPE_BACK_TO_NORMAL,
        (Combat, Lost) => SUBTYPE_COMBAT_TO_LOST,
        (Lost, Combat) => SUBTYPE_LOST_TO_COMBAT,
        (Lost, Calm | Alert) => SUBTYPE_LOST_TO_NORMAL,
        _ => return None,
    })
}

/// The line to say when the actor has none of `subtype`: a change into
/// combat says the plain to-combat line.
fn fallback(subtype: [u8; 4]) -> Option<[u8; 4]> {
    (subtype == SUBTYPE_ALERT_TO_COMBAT || subtype == SUBTYPE_LOST_TO_COMBAT)
        .then_some(SUBTYPE_TO_COMBAT)
}

/// An actor near the player.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Nearby {
    pub actor: GlobalFormId,
    /// From the player, game units.
    pub distance: f32,
    pub sees_player: bool,
    pub mood: Mood,
    /// Where it stands (world units): two actors that stand near each
    /// other may talk ([`crate::story`]).
    pub at: [f32; 3],
    /// What its running procedure overrides of its package's interrupt
    /// flags.
    pub overrides: InterruptOverride,
}

/// Which of the calm lines the package lets an actor say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct May {
    hello: bool,
    idle: bool,
}

/// The timers the masters set, seconds (`GMST`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Timers {
    /// `fAIGreetingTimer`.
    pub greeting: f32,
    /// `fIdleChatterCommentTimer` and `...Max`.
    pub idle: (f32, f32),
    /// `fCombatDialogueAttackMinElapsedTime` and `...Max...`.
    pub attack: (f32, f32),
    /// `fCombatDialogueTauntMinElapsedTime` and `...Max...`.
    pub taunt: (f32, f32),
    /// `fCombatDetectionDialogueIdleMinElapsedTime` and `...Max...`.
    pub detection: (f32, f32),
}

impl Default for Timers {
    fn default() -> Self {
        Timers {
            greeting: 5.0,
            idle: (10.0, 20.0),
            attack: (5.0, 10.0),
            taunt: (10.0, 30.0),
            detection: (10.0, 25.0),
        }
    }
}

impl Timers {
    const NAMES: [&'static str; 9] = [
        "fAIGreetingTimer",
        "fIdleChatterCommentTimer",
        "fIdleChatterCommentTimerMax",
        "fCombatDialogueAttackMinElapsedTime",
        "fCombatDialogueAttackMaxElapsedTime",
        "fCombatDialogueTauntMinElapsedTime",
        "fCombatDialogueTauntMaxElapsedTime",
        "fCombatDetectionDialogueIdleMinElapsedTime",
        "fCombatDetectionDialogueIdleMaxElapsedTime",
    ];

    /// The timers of the load order's settings.
    fn from_world(world: &sky_world::World<'_>) -> Timers {
        let v = sky_world::settings::float_settings(world, &Self::NAMES);
        let d = Timers::default();
        // A setting that is missing, not finite or not positive is the
        // vanilla value.
        let get = |i: usize, default: f32| match v[i] {
            Some(x) if x.is_finite() && x > 0.0 => x,
            _ => default,
        };
        let pair = |lo: usize, hi: usize, d: (f32, f32)| {
            let (a, b) = (get(lo, d.0), get(hi, d.1));
            (a.min(b), a.max(b))
        };
        Timers {
            greeting: get(0, d.greeting),
            idle: pair(1, 2, d.idle),
            attack: pair(3, 4, d.attack),
            taunt: pair(5, 6, d.taunt),
            detection: pair(7, 8, d.detection),
        }
    }
}

/// One actor's timers.
#[derive(Debug, Clone, PartialEq)]
struct Own {
    mood: Mood,
    /// It said hello and the player has not been away since.
    greeted: bool,
    /// Seconds since the player was last near and in sight.
    away: f32,
    /// Seconds to the next idle comment, attack bark and taunt.
    idle: f32,
    attack: f32,
    taunt: f32,
    /// Seconds to its next alert or lost idle line.
    detect: f32,
    /// Seconds before it may say another line of coming to notice or
    /// ceasing to notice the player.
    quiet: f32,
}

/// What the runtime keeps of ambient lines.
#[derive(Default)]
pub(crate) struct Ambient {
    timers: Option<Timers>,
    actors: BTreeMap<GlobalFormId, Own>,
    /// Actors with a line being said.
    pub(crate) speaking: BTreeSet<GlobalFormId>,
    /// The procedure overrides of the actors listed last.
    overrides: BTreeMap<GlobalFormId, InterruptOverride>,
    /// `PKDT` interrupt flags by package (record data; None for one that
    /// cannot be read).
    package_flags: BTreeMap<GlobalFormId, Option<u16>>,
    /// The actors listed last, for what the player does between looks
    /// ([`crate::remarks`]).
    pub(crate) near: Vec<Nearby>,
    /// The bodies nobody has found, with their killers
    /// ([`crate::bodies`]).
    pub(crate) bodies: Vec<(GlobalFormId, Option<GlobalFormId>)>,
    /// The pauses of the barks of events ([`crate::barks`]).
    pub(crate) barks: crate::barks::Barks,
}

impl Ambient {
    /// `actor` has greeted the player (it answered an activation): no
    /// approach hello until the player has been away, counted from now (it
    /// may not have seen the player behind it for long).
    pub(crate) fn greeted(&mut self, actor: GlobalFormId) {
        if let Some(own) = self.actors.get_mut(&actor) {
            own.greeted = true;
            own.away = 0.0;
        }
    }

    /// What a load starts over from.
    pub fn clear(&mut self) {
        self.actors.clear();
        self.speaking.clear();
        self.overrides.clear();
        self.package_flags.clear();
        self.near.clear();
        self.bodies.clear();
        self.barks.clear();
    }

    /// Actors with timers.
    pub(crate) fn tracked(&self) -> usize {
        self.actors.len()
    }
}

/// A moment in `[lo, hi]` seconds, from a random number.
pub(crate) fn between((lo, hi): (f32, f32), r: u64) -> f32 {
    let t = (r >> 11) as f32 / (1u64 << 53) as f32;
    lo + (hi - lo) * t
}

/// What an actor does in a tick: the subtype it says, if any.
/// Pure: the timers in `own` run by `dt`, `rand` gives the next random
/// number, `room` says whether another line may be said.
fn tick(
    own: &mut Own,
    n: &Nearby,
    dt: f32,
    timers: &Timers,
    room: bool,
    may: May,
    rand: &mut dyn FnMut() -> u64,
) -> Option<[u8; 4]> {
    own.quiet = (own.quiet - dt).max(0.0);
    if n.mood != own.mood {
        let from = std::mem::replace(&mut own.mood, n.mood);
        own.attack = between(timers.attack, rand());
        own.taunt = between(timers.taunt, rand());
        own.detect = between(timers.detection, rand());
        let line = change_line(from, n.mood);
        // The meter flickers at the edge of noticing: one line of coming
        // or going between calm and alert in a while.
        let flicker =
            matches!(from, Mood::Calm | Mood::Alert) && matches!(n.mood, Mood::Calm | Mood::Alert);
        if room && let Some(l) = line {
            if !flicker {
                return Some(l);
            }
            if own.quiet <= 0.0 {
                own.quiet = timers.detection.0;
                return Some(l);
            }
        }
    }
    match own.mood {
        Mood::Alert | Mood::Lost => {
            own.detect -= dt;
            if own.detect <= 0.0 && room {
                own.detect = between(timers.detection, rand());
                return Some(if own.mood == Mood::Alert {
                    SUBTYPE_ALERT_IDLE
                } else {
                    SUBTYPE_LOST_IDLE
                });
            }
            None
        }
        Mood::Combat => {
            own.attack -= dt;
            own.taunt -= dt;
            if own.attack <= 0.0 && room {
                own.attack = between(timers.attack, rand());
                return Some(SUBTYPE_ATTACK);
            }
            if own.taunt <= 0.0 && room {
                own.taunt = between(timers.taunt, rand());
                return Some(SUBTYPE_TAUNT);
            }
            None
        }
        Mood::Calm => {
            let near = n.sees_player && n.distance <= HELLO_RANGE;
            if near {
                own.away = 0.0;
            } else {
                own.away += dt;
                if own.away >= timers.greeting {
                    own.greeted = false;
                }
            }
            if near && !own.greeted {
                if !may.hello {
                    own.greeted = true;
                } else if room {
                    own.greeted = true;
                    return Some(SUBTYPE_HELLO);
                }
            }
            if n.distance > IDLE_RANGE {
                return None;
            }
            own.idle -= dt;
            if own.idle <= 0.0 && (room || !may.idle) {
                own.idle = between(timers.idle, rand());
                return may.idle.then_some(SUBTYPE_IDLE);
            }
            None
        }
    }
}

impl State {
    pub(crate) fn ambient_timers(&mut self) -> Timers {
        if let Some(t) = self.ambient.timers {
            return t;
        }
        let t = Timers::from_world(&self.world);
        self.ambient.timers = Some(t);
        t
    }

    /// The interrupt flags `actor`'s current package gives it, with the
    /// running procedure's override; None when it runs no package that
    /// can be read.
    pub(crate) fn interrupt_flags(&mut self, actor: GlobalFormId) -> Option<u16> {
        let package = *self.actors.packages.get(&actor)?;
        let base = match self.ambient.package_flags.get(&package) {
            Some(&f) => f,
            None => {
                let read = self.world.with_record(package, |_, body| {
                    Pack::decode(body, false)
                        .ok()
                        .and_then(|p| p.general)
                        .map(|g| g.interrupt_flags)
                });
                let f = read.and_then(Result::ok).flatten();
                self.ambient.package_flags.insert(package, f);
                f
            }
        };
        let over = self.ambient.overrides.get(&actor).copied();
        base.map(|f| over.unwrap_or_default().apply(f))
    }

    /// Whether `actor`'s package allows what `flag` names
    /// ([`sky_records::package::interrupt`]). One with no package may.
    pub(crate) fn package_allows(&mut self, actor: GlobalFormId, flag: u16) -> bool {
        self.interrupt_flags(actor).is_none_or(|f| f & flag != 0)
    }

    /// Reads the settings the timers come from, off the frame.
    pub(crate) fn warm_ambient(&mut self) {
        self.ambient_timers();
    }

    /// Lets `dt` seconds pass for the actors in `nearby` (nearest
    /// first), and asks for the lines whose timers ran out. An actor
    /// that is not listed forgets its timers.
    pub(crate) fn ambient_update(&mut self, dt: f32, nearby: &[Nearby]) {
        let dt = if dt.is_finite() {
            dt.clamp(0.0, 5.0)
        } else {
            0.0
        };
        let timers = self.ambient_timers();
        self.barks_tick(dt);
        let listed: BTreeSet<_> = nearby.iter().take(MAX_ACTORS).map(|n| n.actor).collect();
        self.ambient.actors.retain(|a, _| listed.contains(a));
        // One saying its own line stays busy, listed or not.
        let dialogue = &self.dialogue;
        self.ambient
            .speaking
            .retain(|a| listed.contains(a) || dialogue.speaks_own_line(*a));
        self.ambient.overrides = nearby
            .iter()
            .take(MAX_ACTORS)
            .filter(|n| n.overrides != InterruptOverride::default())
            .map(|n| (n.actor, n.overrides))
            .collect();
        // Nobody speaks to the player, or near, while it talks to someone.
        if self.dialogue.with.is_some() {
            return;
        }
        let now = &nearby[..nearby.len().min(MAX_ACTORS)];
        let bumped = crate::remarks::bumped(&self.ambient.near, now);
        self.ambient.near = now.to_vec();
        if let Some(actor) = bumped {
            self.remark_on(crate::remarks::Deed::Bump(actor));
        }
        self.social_update(dt, nearby);
        for n in nearby.iter().take(MAX_ACTORS) {
            if !n.distance.is_finite() || self.is_dead(n.actor) == Some(true) {
                continue;
            }
            let room = self.ambient.speaking.len() < MAX_LINES
                && !self.ambient.speaking.contains(&n.actor)
                && !self.dialogue.speaks_a_shout(n.actor);
            let mut own = match self.ambient.actors.remove(&n.actor) {
                Some(o) => o,
                None => {
                    let r = self.next_random();
                    // Seen first in a fight, it is going into it.
                    Own {
                        mood: Mood::Calm,
                        // Seen first while it says a line of its
                        // own: an activation's, or a cry at the player.
                        greeted: self.ambient.speaking.contains(&n.actor),
                        away: 0.0,
                        idle: between(timers.idle, r),
                        attack: between(timers.attack, r.rotate_left(21)),
                        taunt: between(timers.taunt, r.rotate_left(42)),
                        detect: between(timers.detection, r.rotate_left(7)),
                        quiet: 0.0,
                    }
                }
            };
            let may = May {
                hello: self.package_allows(n.actor, interrupt::HELLOS_TO_PLAYER),
                idle: self.package_allows(n.actor, interrupt::IDLE_CHATTER),
            };
            let mut rng = self.rng;
            let mut next = || {
                let mut x = rng;
                x ^= x >> 12;
                x ^= x << 25;
                x ^= x >> 27;
                rng = x;
                x.wrapping_mul(0x2545_F491_4F6C_DD1D)
            };
            let said = tick(&mut own, n, dt, &timers, room, may, &mut next);
            self.rng = rng;
            self.ambient.actors.insert(n.actor, own);
            let Some(subtype) = said else { continue };
            let found = (subtype == SUBTYPE_HELLO)
                .then(|| self.blocking_hello(n.actor))
                .flatten()
                .or_else(|| self.subtype_info(subtype, n.actor, None))
                .or_else(|| fallback(subtype).and_then(|f| self.subtype_info(f, n.actor, None)));
            if let Some((topic, _)) = found
                && self
                    .queue_say(n.actor, topic, SayFor::Ambient(n.actor))
                    .is_some()
            {
                self.ambient.speaking.insert(n.actor);
            }
        }
    }

    /// The line `actor` said on its own is over.
    pub(crate) fn ambient_line_over(&mut self, actor: GlobalFormId) {
        self.ambient.speaking.remove(&actor);
        self.owed_barks(actor);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(distance: f32, sees: bool, mood: Mood) -> Nearby {
        Nearby {
            actor: GlobalFormId::new(0, 1),
            distance,
            sees_player: sees,
            mood,
            at: [distance, 0.0, 0.0],
            overrides: InterruptOverride::default(),
        }
    }

    fn own(mood: Mood) -> Own {
        Own {
            mood,
            greeted: false,
            away: 0.0,
            idle: 15.0,
            attack: 7.0,
            taunt: 20.0,
            detect: 17.5,
            quiet: 0.0,
        }
    }

    /// Runs `tick` with the middle of every range.
    fn run(o: &mut Own, n: &Nearby, dt: f32, room: bool) -> Option<[u8; 4]> {
        run_may(
            o,
            n,
            dt,
            room,
            May {
                hello: true,
                idle: true,
            },
        )
    }

    fn run_may(o: &mut Own, n: &Nearby, dt: f32, room: bool, may: May) -> Option<[u8; 4]> {
        tick(o, n, dt, &Timers::default(), room, may, &mut || {
            u64::MAX / 2
        })
    }

    #[test]
    fn what_the_package_holds_back_is_not_said_later_at_once() {
        let shut = May {
            hello: false,
            idle: false,
        };
        let n = near(100.0, true, Mood::Calm);
        let mut o = own(Mood::Calm);
        // Neither, however long, and also with every line in use.
        for room in [true, false] {
            for _ in 0..200 {
                assert_eq!(run_may(&mut o, &n, 0.25, room, shut), None);
            }
        }
        // Allowed again with the player still there: no hello, and the
        // idle comment waits out a new timer.
        assert_eq!(run(&mut o, &n, 0.25, true), None);
        assert!(o.idle > 0.0);
        // Gone and back, it greets.
        run(&mut o, &near(900.0, true, Mood::Calm), 5.0, true);
        assert_eq!(run(&mut o, &n, 0.25, true), Some(SUBTYPE_HELLO));
        // One flag does not shut the other.
        let mut p = own(Mood::Calm);
        let only_idle = May {
            hello: false,
            idle: true,
        };
        assert_eq!(
            run_may(&mut p, &n, 16.0, true, only_idle),
            Some(SUBTYPE_IDLE)
        );
    }

    #[test]
    fn a_calm_actor_that_sees_the_player_near_says_hello_once() {
        let mut o = own(Mood::Calm);
        let t = Timers::default();
        // Too far, or not seeing the player: nothing.
        assert_eq!(
            run(
                &mut o,
                &near(HELLO_RANGE + 1.0, true, Mood::Calm),
                0.25,
                true
            ),
            None
        );
        assert_eq!(
            run(&mut o, &near(100.0, false, Mood::Calm), 0.25, true),
            None
        );
        assert_eq!(
            run(&mut o, &near(100.0, true, Mood::Calm), 0.25, true),
            Some(SUBTYPE_HELLO)
        );
        // Staying near does not repeat it.
        for _ in 0..8 {
            assert_eq!(
                run(&mut o, &near(100.0, true, Mood::Calm), 0.25, true),
                None
            );
        }
        // Gone for fAIGreetingTimer seconds, it greets again on return.
        run(&mut o, &near(900.0, true, Mood::Calm), t.greeting, true);
        assert_eq!(
            run(&mut o, &near(100.0, true, Mood::Calm), 0.25, true),
            Some(SUBTYPE_HELLO)
        );
    }

    #[test]
    fn a_short_walk_away_is_not_a_new_arrival() {
        let mut o = own(Mood::Calm);
        assert_eq!(
            run(&mut o, &near(100.0, true, Mood::Calm), 0.25, true),
            Some(SUBTYPE_HELLO)
        );
        run(&mut o, &near(900.0, true, Mood::Calm), 1.0, true);
        assert_eq!(
            run(&mut o, &near(100.0, true, Mood::Calm), 0.25, true),
            None
        );
    }

    #[test]
    fn without_room_the_hello_waits() {
        let mut o = own(Mood::Calm);
        assert_eq!(
            run(&mut o, &near(100.0, true, Mood::Calm), 0.25, false),
            None
        );
        assert!(!o.greeted);
        assert_eq!(
            run(&mut o, &near(100.0, true, Mood::Calm), 0.25, true),
            Some(SUBTYPE_HELLO)
        );
    }

    #[test]
    fn idle_comments_come_when_the_timer_runs_out_and_the_timer_restarts() {
        let mut o = own(Mood::Calm);
        o.greeted = true;
        let n = near(400.0, false, Mood::Calm);
        assert_eq!(run(&mut o, &n, 14.0, true), None);
        assert_eq!(run(&mut o, &n, 1.5, true), Some(SUBTYPE_IDLE));
        // The middle of 10..20.
        assert!((o.idle - 15.0).abs() < 0.01, "{}", o.idle);
        // Out of range the timer stands still.
        let far = near(IDLE_RANGE + 50.0, false, Mood::Calm);
        assert_eq!(run(&mut o, &far, 60.0, true), None);
        assert!((o.idle - 15.0).abs() < 0.01);
    }

    #[test]
    fn a_fight_says_the_combat_line_then_attacks_and_taunts_on_their_timers() {
        let mut o = own(Mood::Calm);
        let fight = near(50.0, true, Mood::Combat);
        assert_eq!(run(&mut o, &fight, 0.25, true), Some(SUBTYPE_TO_COMBAT));
        // The timers were set when the fight began: 5..10 and 10..30.
        assert_eq!(run(&mut o, &fight, 7.0, true), None);
        assert_eq!(run(&mut o, &fight, 1.0, true), Some(SUBTYPE_ATTACK));
        // The taunt is due 20 s after the start; the attack waits.
        o.attack = 100.0;
        assert_eq!(run(&mut o, &fight, 11.9, true), None);
        assert_eq!(run(&mut o, &fight, 0.2, true), Some(SUBTYPE_TAUNT));
        // It stops: the back-to-normal line.
        assert_eq!(
            run(&mut o, &near(50.0, true, Mood::Calm), 0.25, true),
            Some(SUBTYPE_BACK_TO_NORMAL)
        );
    }

    #[test]
    fn an_actor_with_no_room_does_not_bark_but_keeps_its_timer_due() {
        let mut o = own(Mood::Combat);
        let fight = near(50.0, true, Mood::Combat);
        assert_eq!(run(&mut o, &fight, 8.0, false), None);
        assert_eq!(run(&mut o, &fight, 0.0, true), Some(SUBTYPE_ATTACK));
    }

    #[test]
    fn every_change_of_mood_has_its_line_or_none() {
        use Mood::{Alert, Calm, Combat, Lost};
        let all = [Calm, Alert, Combat, Lost];
        let said: Vec<_> = all
            .iter()
            .flat_map(|&a| all.iter().map(move |&b| (a, b)))
            .filter_map(|(a, b)| change_line(a, b).map(|l| ((a, b), l)))
            .collect();
        assert_eq!(said.len(), 9, "{said:?}");
        assert_eq!(change_line(Calm, Alert), Some(*b"NOTA"));
        assert_eq!(change_line(Alert, Combat), Some(*b"ALTC"));
        assert_eq!(change_line(Alert, Calm), Some(*b"ALTN"));
        assert_eq!(change_line(Combat, Lost), Some(*b"COLO"));
        assert_eq!(change_line(Lost, Combat), Some(*b"LOTC"));
        assert_eq!(change_line(Lost, Calm), Some(*b"LOTN"));
        // Staying put says nothing, and fights start with the old line.
        for m in all {
            assert_eq!(change_line(m, m), None);
        }
        assert_eq!(change_line(Calm, Combat), Some(SUBTYPE_TO_COMBAT));
        // A line into combat falls back to the plain one, no other does.
        assert_eq!(fallback(*b"ALTC"), Some(SUBTYPE_TO_COMBAT));
        assert_eq!(fallback(*b"LOTC"), Some(SUBTYPE_TO_COMBAT));
        assert_eq!(fallback(*b"ALTN"), None);
    }

    #[test]
    fn noticing_the_player_goes_through_alert_to_a_fight_or_back() {
        let mut o = own(Mood::Calm);
        let alert = near(300.0, true, Mood::Alert);
        assert_eq!(
            run(&mut o, &alert, 0.25, true),
            Some(SUBTYPE_NORMAL_TO_ALERT)
        );
        // The idle timer was set at the change: 10..25 s, here the middle.
        assert_eq!(run(&mut o, &alert, 17.0, true), None);
        assert_eq!(run(&mut o, &alert, 1.0, true), Some(SUBTYPE_ALERT_IDLE));
        assert!((o.detect - 17.5).abs() < 0.01, "{}", o.detect);
        assert_eq!(
            run(&mut o, &near(300.0, true, Mood::Combat), 0.25, true),
            Some(SUBTYPE_ALERT_TO_COMBAT)
        );
        // Another actor that was alert and calms down.
        let mut p = own(Mood::Alert);
        assert_eq!(
            run(&mut p, &near(300.0, false, Mood::Calm), 0.25, true),
            Some(SUBTYPE_ALERT_TO_NORMAL)
        );
    }

    #[test]
    fn losing_the_player_in_a_fight_says_lost_lines_until_it_gives_up_or_finds_it() {
        let mut o = own(Mood::Combat);
        let lost = near(300.0, false, Mood::Lost);
        assert_eq!(run(&mut o, &lost, 0.25, true), Some(SUBTYPE_COMBAT_TO_LOST));
        // No attack or taunt while it senses nothing.
        assert_eq!(run(&mut o, &lost, 16.0, true), None);
        assert_eq!(run(&mut o, &lost, 2.0, true), Some(SUBTYPE_LOST_IDLE));
        let mut found = o.clone();
        assert_eq!(
            run(&mut found, &near(300.0, true, Mood::Combat), 0.25, true),
            Some(SUBTYPE_LOST_TO_COMBAT)
        );
        assert_eq!(
            run(&mut o, &near(300.0, false, Mood::Calm), 0.25, true),
            Some(SUBTYPE_LOST_TO_NORMAL)
        );
    }

    #[test]
    fn the_meter_flickering_at_the_edge_of_noticing_does_not_repeat_the_line() {
        let mut o = own(Mood::Calm);
        let (alert, calm) = (
            near(300.0, true, Mood::Alert),
            near(300.0, false, Mood::Calm),
        );
        assert_eq!(
            run(&mut o, &alert, 0.25, true),
            Some(SUBTYPE_NORMAL_TO_ALERT)
        );
        assert_eq!(run(&mut o, &calm, 0.25, true), None);
        assert_eq!(run(&mut o, &alert, 0.25, true), None);
        // Ten seconds on (`fCombatDetectionDialogueIdleMinElapsedTime`) it
        // is a new notice.
        assert_eq!(
            run(&mut o, &calm, 10.0, true),
            Some(SUBTYPE_ALERT_TO_NORMAL)
        );
        run(&mut o, &calm, 10.0, true);
        assert_eq!(
            run(&mut o, &alert, 0.25, true),
            Some(SUBTYPE_NORMAL_TO_ALERT)
        );
        // A fight is never held back by it.
        let mut p = own(Mood::Calm);
        run(&mut p, &alert, 0.25, true);
        assert_eq!(
            run(&mut p, &near(300.0, true, Mood::Combat), 0.25, true),
            Some(SUBTYPE_ALERT_TO_COMBAT)
        );
    }

    #[test]
    fn settings_make_the_ranges() {
        assert_eq!(between((10.0, 20.0), 0), 10.0);
        assert!(between((10.0, 20.0), u64::MAX) < 20.0001);
        assert!((between((10.0, 20.0), u64::MAX / 2) - 15.0).abs() < 0.001);
    }
}
