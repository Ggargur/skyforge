//! Barks of events: the lines an actor says because something happened to
//! it or in front of it, as opposed to the timers of [`crate::ambient`].
//!
//! | what | subtype | said by | when |
//! |---|---|---|---|
//! | hit | `HIT_` | the one hit | a blow hurts it and it stands |
//! | block | `BLOC` | the one hit | it blocked the blow |
//! | power attack | `POAT` | the attacker | it swings a power attack |
//! | bleedout | `BLED` | the one hit | the blow puts it down bleeding out |
//! | death | `DETH` | the one hit | the blow kills it (heard though it is dead) |
//! | steal | `STEA` | each witness | the player stole something in sight |
//! | assault | `ASSA` | each witness | the player attacked someone in sight |
//! | murder | `MURD` | each witness | the player killed someone in sight |
//! | trespass | `TRES` | each witness | the player trespassed in sight |
//! | pickpocket | `PICC` | each witness | the player was caught pickpocketing |
//! | no-crime variants | `ASNC`, `MUNC`, `STFN`, `TRAN`, `PICN` | each witness on no hostile terms, the victim first | the same, when it costs the player no bounty |
//! | bash | `BASH` | the one bashing | it starts a bash |
//! | flee | `FLEE` | the one fleeing | it turns to run from the fight |
//!
//! A friend's blow (one the victim does not fight) draws `HIT_` only when
//! the victim's package has "Friendly fire comments" (CK wiki "Package
//! Flags", <https://ck.uesp.net/wiki/Package_Flags>). A friend is one by
//! relationship rank ("Friendly Fire",
//! <https://ck.uesp.net/wiki/Friendly_Fire>, for the player), which wins
//! over the factions ("Relationship",
//! <https://ck.uesp.net/wiki/Relationship>); without one, by faction.
//! TODO(unverified): that the flag works the same between others, for
//! friends by faction, and for the player's teammates. "Package Flags"'s
//! "Reaction to player actions"
//! and "Greet corpse behavior" gate the lines of [`crate::remarks`] and
//! [`crate::bodies`].
//!
//! The lines go through the path of the ambient ones
//! ([`crate::Runtime::take_say_requests`]): the first valid response of the
//! subtype's topics, voiced where the speaker stands. The names of the
//! subtypes are the game settings' (`sTopicSubtypeTextCombat...`); the
//! masters hold 311 `HIT_` responses, 140 `DETH`, 76 `BLED`, 69 `POAT`, 46
//! `BASH`, 45 `BLOC`, 30 `STEA`, 91 `TRES`, 29 `MURD`, 24 `ASSA` and 20
//! `PICC`; the `...NC` ones 8 `ASNC`, 9 `MUNC`, 6 `STFN`, 5 `TRAN` and 7
//! `PICN` topics (28, 27, 16, 13 and 24 responses), `BASH` 21 topics and
//! `FLEE` 20.
//!
//! TODO(unverified): the pages (UESP's dialogue subtypes, the CK wiki's
//! Combat tab) give the names and not who says what or how often. Read
//! here: the subject of `HIT_`, `BLOC`, `BLED` and `DETH` is the actor they
//! happen to, of `POAT` the attacker, of the crime lines each witness (at
//! most [`MAX_WITNESS_LINES`] of them). An actor barks at most once every
//! `fCombatDialogueAttackMinElapsedTime` seconds (a guess at a rate: hits
//! come faster than any actor talks), except for its death.
//!
//! The `...NC` lines: nothing public says what "NC" stands for. What the
//! masters' responses show is lines of the victim ("What have I done,
//! Listener?", condition `IsActorAVictim`) and of witnesses to what is no
//! crime (a murder Cicero cheers, a follower letting the player take what
//! is its own: "Help yourself, by all means"), so they are read as the
//! lines of a crime that costs no bounty: the faction does not keep one,
//! ignores that kind of crime or the victim has no crime faction. They
//! are said first, by the victim (when it saw who did it) and then each
//! witness (the three at most), but only by those that neither fight the
//! player nor would attack it on sight: the masters' texts are of people
//! on good terms with it. The victim's `...NC` line takes the place of
//! its `HIT_` one. An actor with no valid `...NC` response says the plain
//! crime line.
//! TODO(unverified): the original's rule for when an `...NC` line is said.
//! `BASH` and `FLEE` are said as the combat AI starts the bash or turns
//! to run (the masters' `FLEE` lines are conditioned on burning or on the
//! voice, `BASH` on the voice). `FLEE` does not wait out the pause and
//! takes the place of a `HIT_` line not said yet (the blow that drives an
//! actor off makes it bark first); after a line already being voiced, it
//! follows. Not done: `ALKL` (an ally killed), `AVTH`
//! (avoid threat), `YIEL` and `ACYI` (yielding): their responses in the
//! masters are mostly empty, and the AI has no yielding. The detection
//! lines are said by [`crate::ambient`].
//!
//! Who has a bark waiting is per session: a load clears it, and an entry
//! runs out with its seconds.

use std::collections::{BTreeMap, BTreeSet};

use sky_loadorder::GlobalFormId;
use sky_records::dialogue::{
    SUBTYPE_ASSAULT, SUBTYPE_ASSAULT_NC, SUBTYPE_BLEEDOUT, SUBTYPE_BLOCK, SUBTYPE_DEATH,
    SUBTYPE_FLEE, SUBTYPE_HIT, SUBTYPE_MURDER, SUBTYPE_MURDER_NC, SUBTYPE_PICKPOCKET,
    SUBTYPE_PICKPOCKET_NC, SUBTYPE_POWER_ATTACK, SUBTYPE_STEAL, SUBTYPE_STEAL_NC, SUBTYPE_TRESPASS,
    SUBTYPE_TRESPASS_NC,
};
use sky_records::package::interrupt;
use sky_records::social::{REACTION_ALLY, REACTION_FRIEND};

use crate::actor_values::{Hit, HitOutcome};
use crate::ambient::MAX_LINES;
use crate::crime::CrimeKind;
use crate::dialogue::{SayFor, SayStage};
use crate::regard::attacks_on_sight;
use crate::state::State;

/// Witnesses of one crime that say a line, at most.
pub const MAX_WITNESS_LINES: usize = 3;
/// Actors waiting out their pause, at most; past it nobody new barks.
pub const MAX_PAUSED: usize = 256;

/// The barks of the session.
#[derive(Debug, Default)]
pub(crate) struct Barks {
    /// Seconds each actor that barked must still wait.
    paused: BTreeMap<GlobalFormId, f32>,
    /// Actors that turned to run while saying a line of their own: they
    /// cry out when it ends.
    owed_flee: BTreeSet<GlobalFormId>,
    /// Seconds before the player's deeds are remarked on again
    /// ([`crate::remarks`]).
    pub(crate) remark_wait: f32,
}

impl Barks {
    pub fn clear(&mut self) {
        self.paused.clear();
        self.owed_flee.clear();
        self.remark_wait = 0.0;
    }

    /// Lets `dt` seconds pass.
    pub fn tick(&mut self, dt: f32) {
        self.remark_wait = (self.remark_wait - dt).max(0.0);
        self.paused.retain(|_, left| {
            *left -= dt;
            *left > 0.0
        });
    }

    /// Actors waiting out their pause.
    pub fn waiting(&self) -> usize {
        self.paused.len()
    }
}

/// The subtype a witness says of `kind`, if there is one.
pub fn crime_subtype(kind: CrimeKind) -> Option<[u8; 4]> {
    Some(match kind {
        CrimeKind::Assault => SUBTYPE_ASSAULT,
        CrimeKind::Murder => SUBTYPE_MURDER,
        CrimeKind::Trespass => SUBTYPE_TRESPASS,
        CrimeKind::Pickpocket => SUBTYPE_PICKPOCKET,
        CrimeKind::Theft(_) => SUBTYPE_STEAL,
        CrimeKind::Escape | CrimeKind::Werewolf => return None,
    })
}

/// The subtype of what a crime that costs no bounty makes the victim and
/// the witnesses say, if there is one.
pub fn no_crime_subtype(kind: CrimeKind) -> Option<[u8; 4]> {
    Some(match kind {
        CrimeKind::Assault => SUBTYPE_ASSAULT_NC,
        CrimeKind::Murder => SUBTYPE_MURDER_NC,
        CrimeKind::Trespass => SUBTYPE_TRESPASS_NC,
        CrimeKind::Pickpocket => SUBTYPE_PICKPOCKET_NC,
        CrimeKind::Theft(_) => SUBTYPE_STEAL_NC,
        CrimeKind::Escape | CrimeKind::Werewolf => return None,
    })
}

/// What a blow makes its victim say: the blocked blow its block, else what
/// became of it.
pub fn victim_subtype(blocked: bool, outcome: HitOutcome) -> Option<[u8; 4]> {
    match outcome {
        HitOutcome::Killed => Some(SUBTYPE_DEATH),
        HitOutcome::BleedingOut => Some(SUBTYPE_BLEEDOUT),
        HitOutcome::Damaged(_) if blocked => Some(SUBTYPE_BLOCK),
        HitOutcome::Damaged(_) => Some(SUBTYPE_HIT),
        HitOutcome::Ignored => None,
    }
}

impl State {
    /// Lets the pauses of the barks run.
    pub(crate) fn barks_tick(&mut self, dt: f32) {
        self.ambient.barks.tick(dt);
    }

    /// Makes `actor` bark a response of `subtype`. False when it does not:
    /// it is the player or no actor, it is dead (`dying`: it just died,
    /// and says its last line), it speaks already, it barked a moment
    /// ago (`dying`: no matter), too many speak or no response is valid
    /// (it waits out the pause then too). It does not cut off a line it
    /// says already, its own, a scene's or a script's.
    pub(crate) fn bark(&mut self, actor: GlobalFormId, subtype: [u8; 4], dying: bool) -> bool {
        self.bark_of(actor, &[subtype], dying)
    }

    /// Like [`State::bark`], with the first of `subtypes` that has a valid
    /// response.
    pub(crate) fn bark_of(
        &mut self,
        actor: GlobalFormId,
        subtypes: &[[u8; 4]],
        dying: bool,
    ) -> bool {
        if !self.may_bark(actor, dying) {
            return false;
        }
        let Some((topic, _)) = subtypes
            .iter()
            .find_map(|&s| self.subtype_info(s, actor, None))
        else {
            // It has no line to say (a creature without `HIT_` ones): it
            // does not look again for a while.
            if !dying {
                let pause = self.ambient_timers().attack.0;
                self.ambient.barks.paused.insert(actor, pause);
            }
            return false;
        };
        self.queue_bark(actor, topic, None, dying)
    }

    /// Whether `actor` is free to bark now.
    pub(crate) fn may_bark(&mut self, actor: GlobalFormId, dying: bool) -> bool {
        if actor == self.player || self.npc_base(actor).is_none() || self.dialogue.with.is_some() {
            return false;
        }
        if !dying && self.is_dead(actor) == Some(true) {
            return false;
        }
        let amb = &self.ambient;
        amb.speaking.len() < MAX_LINES
            && !amb.speaking.contains(&actor)
            && !self.dialogue.speaks_a_line(actor)
            && (dying || !amb.barks.paused.contains_key(&actor))
            && amb.barks.waiting() < MAX_PAUSED
    }

    /// Asks for a bark of `topic`: the response `info`, or the first valid
    /// one when the line is taken.
    pub(crate) fn queue_bark(
        &mut self,
        actor: GlobalFormId,
        topic: GlobalFormId,
        info: Option<GlobalFormId>,
        dying: bool,
    ) -> bool {
        let stage = SayStage {
            dying,
            ..SayStage::default()
        };
        if self
            .queue_say_staged(actor, topic, SayFor::Ambient(actor), stage)
            .is_none()
        {
            return false;
        }
        if let Some(r) = self.dialogue.say_requests.last_mut() {
            r.info = info;
        }
        let pause = self.ambient_timers().attack.0;
        self.ambient.speaking.insert(actor);
        self.ambient.barks.paused.insert(actor, pause);
        true
    }

    /// The `FLEE` line of `actor` as it turns to run. The blow that drove
    /// it off made it bark `HIT_` a moment before: the line does not wait
    /// out that pause and takes the place of a `HIT_` one not said yet.
    /// One being said is not cut off: the cry follows it. True when the
    /// line is asked for now.
    pub(crate) fn flee_bark(&mut self, actor: GlobalFormId) -> bool {
        let down = self
            .actors
            .values
            .get(&actor)
            .is_some_and(|v| v.bleeding_out);
        // Checked before anything of its own is dropped: a death line.
        if down || self.is_dead(actor) == Some(true) {
            return false;
        }
        if self.victim_bark(actor, SUBTYPE_FLEE) {
            return true;
        }
        if self.dialogue.speaks_own_line(actor) && self.ambient.barks.owed_flee.len() < MAX_PAUSED {
            self.ambient.barks.owed_flee.insert(actor);
        }
        false
    }

    /// The line `actor` was saying is over: the `FLEE` one it owes.
    pub(crate) fn owed_barks(&mut self, actor: GlobalFormId) {
        if self.ambient.barks.owed_flee.remove(&actor) {
            self.flee_bark(actor);
        }
    }

    /// What a blow makes the two say.
    pub(crate) fn hit_barks(&mut self, h: &Hit, outcome: HitOutcome) {
        if outcome == HitOutcome::Ignored {
            return;
        }
        if h.power
            && let Some(a) = h.attacker
        {
            self.bark(a, SUBTYPE_POWER_ATTACK, false);
        }
        if let Some(subtype) = victim_subtype(h.blocked, outcome)
            && !self.silent_friend(h, subtype)
        {
            self.bark(h.target, subtype, outcome == HitOutcome::Killed);
        }
    }

    /// Whether `subtype` is the `HIT_` line for friendly fire its victim's
    /// package forbids: a blow of one it regards as friend or ally
    /// ([`State::regard`]) or, of the player, on a teammate, that the
    /// victim does not fight.
    fn silent_friend(&mut self, h: &Hit, subtype: [u8; 4]) -> bool {
        let Some(attacker) = h.attacker.filter(|_| subtype == SUBTYPE_HIT) else {
            return false;
        };
        if self.combat_target(h.target) == Some(attacker) {
            return false;
        }
        let friend = (attacker == self.player && self.is_teammate(h.target))
            || matches!(
                self.regard(h.target, attacker),
                REACTION_ALLY | REACTION_FRIEND
            );
        friend && !self.package_allows(h.target, interrupt::FRIENDLY_FIRE_COMMENTS)
    }

    /// Whether `actor` fights the player or would attack it on sight.
    fn against_player(&mut self, actor: GlobalFormId) -> bool {
        let player = self.player;
        if self.combat_target(actor) == Some(player) {
            return true;
        }
        let aggression = self.av_get(actor, "aggression").unwrap_or(0.0);
        aggression >= 1.0 && attacks_on_sight(aggression, self.regard(actor, player))
    }

    /// The victim's `subtype` line, if it has one: it takes the place of
    /// the line of the blow it has not said yet, and does not wait out
    /// that line's pause.
    fn victim_bark(&mut self, victim: GlobalFormId, subtype: [u8; 4]) -> bool {
        if self.subtype_info(subtype, victim, None).is_none() {
            return false;
        }
        self.dialogue.drop_own_requests(victim);
        if !self.dialogue.speaks_a_line(victim) {
            self.ambient.speaking.remove(&victim);
        }
        self.ambient.barks.paused.remove(&victim);
        self.bark(victim, subtype, false)
    }

    /// What the witnesses of a crime of the player say, the `victim` first
    /// when it is one of them (one that saw nothing says nothing).
    /// `costs`: the crime costs a bounty; when it does not, those on no
    /// hostile terms with the player try the `...NC` line first.
    pub(crate) fn crime_barks(
        &mut self,
        kind: CrimeKind,
        victim: Option<GlobalFormId>,
        witnesses: &[GlobalFormId],
        costs: bool,
    ) {
        let Some(plain) = crime_subtype(kind) else {
            return;
        };
        let nc = no_crime_subtype(kind).filter(|_| !costs);
        let victim = victim.filter(|v| witnesses.contains(v));
        let mut speakers: Vec<GlobalFormId> = Vec::with_capacity(witnesses.len());
        speakers.extend(victim);
        for &w in witnesses {
            if !speakers.contains(&w) {
                speakers.push(w);
            }
        }
        self.dialogue.crime_victim = victim;
        let mut said = 0;
        for w in speakers {
            if said >= MAX_WITNESS_LINES {
                break;
            }
            let nc = nc.filter(|_| !self.against_player(w));
            let spoke = match nc {
                Some(nc) if victim == Some(w) => {
                    self.victim_bark(w, nc) || self.bark(w, plain, false)
                }
                Some(nc) => self.bark_of(w, &[nc, plain], false),
                None => self.bark(w, plain, false),
            };
            if spoke {
                said += 1;
                if victim == Some(w) {
                    // Its request, the last queued, is chosen as a victim's.
                    let id = self.dialogue.last_request();
                    self.dialogue.victim_requests.insert(id);
                }
            }
        }
        self.dialogue.crime_victim = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blow_makes_its_victim_say_what_became_of_it() {
        assert_eq!(
            victim_subtype(false, HitOutcome::Damaged(5.0)),
            Some(SUBTYPE_HIT)
        );
        assert_eq!(
            victim_subtype(true, HitOutcome::Damaged(5.0)),
            Some(SUBTYPE_BLOCK)
        );
        assert_eq!(
            victim_subtype(false, HitOutcome::BleedingOut),
            Some(SUBTYPE_BLEEDOUT)
        );
        // A blow that kills is a death, blocked or not.
        assert_eq!(
            victim_subtype(true, HitOutcome::Killed),
            Some(SUBTYPE_DEATH)
        );
        assert_eq!(victim_subtype(false, HitOutcome::Ignored), None);
    }

    #[test]
    fn each_crime_has_its_line_except_the_ones_nobody_comments() {
        assert_eq!(crime_subtype(CrimeKind::Theft(10.0)), Some(SUBTYPE_STEAL));
        assert_eq!(crime_subtype(CrimeKind::Assault), Some(SUBTYPE_ASSAULT));
        assert_eq!(crime_subtype(CrimeKind::Murder), Some(SUBTYPE_MURDER));
        assert_eq!(crime_subtype(CrimeKind::Trespass), Some(SUBTYPE_TRESPASS));
        assert_eq!(
            crime_subtype(CrimeKind::Pickpocket),
            Some(SUBTYPE_PICKPOCKET)
        );
        assert_eq!(crime_subtype(CrimeKind::Escape), None);
        assert_eq!(crime_subtype(CrimeKind::Werewolf), None);
    }

    #[test]
    fn each_crime_has_a_no_crime_variant_where_it_has_a_line() {
        for kind in [
            CrimeKind::Theft(1.0),
            CrimeKind::Assault,
            CrimeKind::Murder,
            CrimeKind::Trespass,
            CrimeKind::Pickpocket,
        ] {
            let (plain, nc) = (
                crime_subtype(kind).unwrap(),
                no_crime_subtype(kind).unwrap(),
            );
            assert_ne!(plain, nc);
        }
        assert_eq!(no_crime_subtype(CrimeKind::Murder), Some(*b"MUNC"));
        assert_eq!(no_crime_subtype(CrimeKind::Theft(1.0)), Some(*b"STFN"));
        assert_eq!(no_crime_subtype(CrimeKind::Escape), None);
        assert_eq!(no_crime_subtype(CrimeKind::Werewolf), None);
    }

    #[test]
    fn pauses_run_out() {
        let a = GlobalFormId::new(0, 1);
        let mut b = Barks::default();
        b.paused.insert(a, 5.0);
        b.tick(4.0);
        assert_eq!(b.waiting(), 1);
        b.tick(1.5);
        assert_eq!(b.waiting(), 0);
        b.paused.insert(a, 5.0);
        b.clear();
        assert_eq!(b.waiting(), 0);
    }
}
