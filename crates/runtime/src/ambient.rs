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
//!
//! The timers are the game settings the masters set (read once from the
//! load order; the vanilla values are the defaults: 5; 10 and 20; 5 and
//! 10; 10 and 30). The CK wiki names the subtypes and the settings'
//! words; it gives no numbers. TODO(unverified): what each setting
//! counts (seconds are assumed), [`HELLO_RANGE`] and [`IDLE_RANGE`]
//! (`fAIMinGreetingDistance`, the setting of the older games, is not in
//! the masters), that a greeting is said once until the player has been
//! away, and the alert and lost states (`ALTC`, `LOIL` and the others of
//! the detection category). The barks of events (hit, block, death, what a
//! witness says of a crime) are in [`crate::barks`].
//!
//! Timers and who has greeted are per session: they are not saved, a
//! load starts them over, and an actor that is not listed any more (it
//! left, or the player changed space) loses them.

use std::collections::{BTreeMap, BTreeSet};

use sky_loadorder::GlobalFormId;
use sky_records::dialogue::{
    SUBTYPE_ATTACK, SUBTYPE_BACK_TO_NORMAL, SUBTYPE_HELLO, SUBTYPE_IDLE, SUBTYPE_TAUNT,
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
    /// Fighting.
    Combat,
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
}

impl Default for Timers {
    fn default() -> Self {
        Timers {
            greeting: 5.0,
            idle: (10.0, 20.0),
            attack: (5.0, 10.0),
            taunt: (10.0, 30.0),
        }
    }
}

impl Timers {
    const NAMES: [&'static str; 7] = [
        "fAIGreetingTimer",
        "fIdleChatterCommentTimer",
        "fIdleChatterCommentTimerMax",
        "fCombatDialogueAttackMinElapsedTime",
        "fCombatDialogueAttackMaxElapsedTime",
        "fCombatDialogueTauntMinElapsedTime",
        "fCombatDialogueTauntMaxElapsedTime",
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
}

/// What the runtime keeps of ambient lines.
#[derive(Default)]
pub(crate) struct Ambient {
    timers: Option<Timers>,
    actors: BTreeMap<GlobalFormId, Own>,
    /// Actors with a line being said.
    pub(crate) speaking: BTreeSet<GlobalFormId>,
    /// The pauses of the barks of events ([`crate::barks`]).
    pub(crate) barks: crate::barks::Barks,
}

impl Ambient {
    /// What a load starts over from.
    pub fn clear(&mut self) {
        self.actors.clear();
        self.speaking.clear();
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
    rand: &mut dyn FnMut() -> u64,
) -> Option<[u8; 4]> {
    if n.mood != own.mood {
        own.mood = n.mood;
        own.attack = between(timers.attack, rand());
        own.taunt = between(timers.taunt, rand());
        if room {
            return Some(match n.mood {
                Mood::Combat => SUBTYPE_TO_COMBAT,
                Mood::Calm => SUBTYPE_BACK_TO_NORMAL,
            });
        }
    }
    match own.mood {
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
            if near && !own.greeted && room {
                own.greeted = true;
                return Some(SUBTYPE_HELLO);
            }
            if n.distance > IDLE_RANGE {
                return None;
            }
            own.idle -= dt;
            if own.idle <= 0.0 && room {
                own.idle = between(timers.idle, rand());
                return Some(SUBTYPE_IDLE);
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
        self.ambient.speaking.retain(|a| listed.contains(a));
        // Nobody speaks to the player, or near, while it talks to someone.
        if self.dialogue.with.is_some() {
            return;
        }
        self.social_update(dt, nearby);
        for n in nearby.iter().take(MAX_ACTORS) {
            if !n.distance.is_finite() || self.is_dead(n.actor) == Some(true) {
                continue;
            }
            let room = self.ambient.speaking.len() < MAX_LINES
                && !self.ambient.speaking.contains(&n.actor);
            let mut own = match self.ambient.actors.remove(&n.actor) {
                Some(o) => o,
                None => {
                    let r = self.next_random();
                    // Seen first in a fight, it is going into it.
                    Own {
                        mood: Mood::Calm,
                        greeted: false,
                        away: 0.0,
                        idle: between(timers.idle, r),
                        attack: between(timers.attack, r.rotate_left(21)),
                        taunt: between(timers.taunt, r.rotate_left(42)),
                    }
                }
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
            let said = tick(&mut own, n, dt, &timers, room, &mut next);
            self.rng = rng;
            self.ambient.actors.insert(n.actor, own);
            let Some(subtype) = said else { continue };
            if let Some((topic, _)) = self.subtype_info(subtype, n.actor, None)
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
        }
    }

    /// Runs `tick` with the middle of every range.
    fn run(o: &mut Own, n: &Nearby, dt: f32, room: bool) -> Option<[u8; 4]> {
        tick(o, n, dt, &Timers::default(), room, &mut || u64::MAX / 2)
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
    fn settings_make_the_ranges() {
        assert_eq!(between((10.0, 20.0), 0), 10.0);
        assert!(between((10.0, 20.0), u64::MAX) < 20.0001);
        assert!((between((10.0, 20.0), u64::MAX / 2) - 15.0).abs() < 0.001);
    }
}
