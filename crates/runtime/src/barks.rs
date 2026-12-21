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
//!
//! The lines go through the path of the ambient ones
//! ([`crate::Runtime::take_say_requests`]): the first valid response of the
//! subtype's topics, voiced where the speaker stands. The names of the
//! subtypes are the game settings' (`sTopicSubtypeTextCombat...`); the
//! masters hold 311 `HIT_` responses, 140 `DETH`, 76 `BLED`, 69 `POAT`, 46
//! `BASH`, 45 `BLOC`, 30 `STEA`, 91 `TRES`, 29 `MURD`, 24 `ASSA` and 20
//! `PICC`.
//!
//! TODO(unverified): the pages (UESP's dialogue subtypes, the CK wiki's
//! Combat tab) give the names and not who says what or how often. Read
//! here: the subject of `HIT_`, `BLOC`, `BLED` and `DETH` is the actor they
//! happen to, of `POAT` the attacker, of the crime lines each witness (at
//! most [`MAX_WITNESS_LINES`] of them). An actor barks at most once every
//! `fCombatDialogueAttackMinElapsedTime` seconds (a guess at a rate: hits
//! come faster than any actor talks), except for its death. Not done:
//! `BASH`, `FLEE`, `ALKL` (an ally killed) and the `...NC` crime lines
//! (which need what "NC" stands for), and the detection lines (the AI has
//! no alert or lost state to say them from).
//!
//! Who has a bark waiting is per session: a load clears it, and an entry
//! runs out with its seconds.

use std::collections::BTreeMap;

use sky_loadorder::GlobalFormId;
use sky_records::dialogue::{
    SUBTYPE_ASSAULT, SUBTYPE_BLEEDOUT, SUBTYPE_BLOCK, SUBTYPE_DEATH, SUBTYPE_HIT, SUBTYPE_MURDER,
    SUBTYPE_PICKPOCKET, SUBTYPE_POWER_ATTACK, SUBTYPE_STEAL, SUBTYPE_TRESPASS,
};

use crate::actor_values::{Hit, HitOutcome};
use crate::ambient::MAX_LINES;
use crate::crime::CrimeKind;
use crate::dialogue::{SayFor, SayStage};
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
}

impl Barks {
    pub fn clear(&mut self) {
        self.paused.clear();
    }

    /// Lets `dt` seconds pass.
    pub fn tick(&mut self, dt: f32) {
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
        if actor == self.player || self.npc_base(actor).is_none() || self.dialogue.with.is_some() {
            return false;
        }
        if !dying && self.is_dead(actor) == Some(true) {
            return false;
        }
        let amb = &self.ambient;
        if amb.speaking.len() >= MAX_LINES
            || amb.speaking.contains(&actor)
            || self.dialogue.speaks_a_line(actor)
            || (!dying && amb.barks.paused.contains_key(&actor))
            || amb.barks.waiting() >= MAX_PAUSED
        {
            return false;
        }
        let Some((topic, _)) = self.subtype_info(subtype, actor, None) else {
            // It has no line to say (a creature without `HIT_` ones): it
            // does not look again for a while.
            if !dying {
                let pause = self.ambient_timers().attack.0;
                self.ambient.barks.paused.insert(actor, pause);
            }
            return false;
        };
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
        let pause = self.ambient_timers().attack.0;
        self.ambient.speaking.insert(actor);
        self.ambient.barks.paused.insert(actor, pause);
        true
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
        if let Some(subtype) = victim_subtype(h.blocked, outcome) {
            self.bark(h.target, subtype, outcome == HitOutcome::Killed);
        }
    }

    /// What the witnesses of a crime of the player say.
    pub(crate) fn crime_barks(&mut self, kind: CrimeKind, witnesses: &[GlobalFormId]) {
        let Some(subtype) = crime_subtype(kind) else {
            return;
        };
        let mut said = 0;
        for &w in witnesses {
            if said >= MAX_WITNESS_LINES {
                break;
            }
            if self.bark(w, subtype, false) {
                said += 1;
            }
        }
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
