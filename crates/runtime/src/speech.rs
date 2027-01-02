//! Speech attempts: bribing and intimidating (and what persuading is).
//!
//! Sources: UESP "Skyrim:Speech" (the bribe and intimidate formulas, the
//! perks, the persuade difficulties) and its talk page (the intimidate
//! check, read from the executable's code by a contributor), the load
//! order's game settings and the `Actor` functions of the Papyrus
//! scripts that vanilla's favor dialogue (`FavorDialogueScript`) calls.
//!
//! # Persuasion
//!
//! Persuading is not an engine function: each persuade topic's responses
//! carry conditions `GetActorValue Speechcraft >= <global>`, the globals
//! being `SpeechVeryEasy`, `SpeechEasy`, `SpeechAverage`, `SpeechHard` and
//! `SpeechVeryHard` (10, 25, 50, 75, 100: UESP's difficulties), and the
//! Persuasion perk's quest stage lowers them (UESP: 10, 18, 35, 53, 70).
//! `GetEquipped` of the Amulet of Articulation passes any of them. Those
//! conditions are evaluated like all the others, so nothing more is
//! needed here. The skill experience of a passed check is the fragment
//! script's (`Game.AdvanceSkill`).
//!
//! # Bribing
//!
//! ```text
//! morality = Morality × fBribeMoralityMult + 1
//! v        = NPC level × fBribeNPCLevelMult + player level
//!            − (player Speech − NPC Speech − 100) × fBribeSpeechcraftMult
//! cost     = v ^ fBribeCostCurve × (fBribeScale × morality)
//! ```
//!
//! UESP's text of the second line has an unmatched parenthesis; this is
//! the reading that balances it. The result goes through the player's
//! "Mod Bribe Amount" perk entry point and is rounded to whole gold
//! (`Actor.GetBribeAmount`). `GetBribeSuccess` is true when the player
//! carries that much. TODO(unverified): the rounding, the entry point's
//! place in the formula (no vanilla perk uses it), and
//! `fBribeMoralityMult` and `fBribeNPCLevelMult`, which no master sets
//! (the defaults here are guesses).
//!
//! # Intimidating
//!
//! ```text
//! c      = (1 + max(−1, (player Speech − NPC Speech) / 100)) ^ fIntimidateSpeechcraftCurve
//! player = player level × c, through the "Mod Player Intimidation" perks
//! NPC    = NPC level × fIntimidateConfidenceMult<Confidence>
//! ```
//!
//! The attempt succeeds when the NPC's number does not exceed the
//! player's (`Actor.WillIntimidateSucceed`, `GetIntimidateSuccess`). The
//! Intimidation perk is a "Mod Player Intimidation" multiplier in the
//! vanilla data. TODO(unverified): the values of
//! `fIntimidateSpeechcraftCurve` and the five confidence multipliers,
//! which no master sets (the defaults here are guesses; Cowardly,
//! Cautious, Average, Brave and Foolhardy are confidence 0 to 4).
//!
//! # State
//!
//! `SetBribed` and `SetIntimidated` mark an actor the player did that to
//! (`IsBribed`, `IsIntimidated`, `IsBribedbyPlayer`,
//! `IsIntimidatedbyPlayer`); the marks are saved (`SPCH`) and go with the
//! actor. TODO(unverified): when the original clears them (vanilla
//! scripts keep the day in `LastBribedIntimidated`).
//!
//! # Bounds
//!
//! At most [`MAX_MARKED`] actors of each kind are remembered.

use std::collections::BTreeSet;

use sky_loadorder::GlobalFormId;
use sky_papyrus::{NativeCall, Value};
use sky_records::perk::entry_point as ep;

use crate::natives::{Native, boolean, lock, this_ref};
use crate::runtime::Runtime;
use crate::state::State;

/// Actors remembered as bribed, and as intimidated, at most.
pub const MAX_MARKED: usize = 4096;
/// Speech's actor value name.
const SPEECH: &str = "speechcraft";

/// The game settings speech attempts read, once.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpeechSettings {
    pub bribe_cost_curve: f32,
    pub bribe_scale: f32,
    pub bribe_speech_mult: f32,
    pub bribe_morality_mult: f32,
    pub bribe_level_mult: f32,
    pub intimidate_speech_curve: f32,
    /// By confidence: Cowardly, Cautious, Average, Brave, Foolhardy.
    pub intimidate_confidence: [f32; 5],
}

impl Default for SpeechSettings {
    /// The masters' values for the three bribe settings they set; the
    /// others are guesses (see the module docs).
    fn default() -> Self {
        SpeechSettings {
            bribe_cost_curve: 1.4,
            bribe_scale: 0.5,
            bribe_speech_mult: 0.1,
            // TODO(unverified): no master sets the next six.
            bribe_morality_mult: 0.5,
            bribe_level_mult: 1.0,
            intimidate_speech_curve: 1.0,
            intimidate_confidence: [0.5, 0.75, 1.0, 1.25, 1.5],
        }
    }
}

impl SpeechSettings {
    const NAMES: [&'static str; 11] = [
        "fBribeCostCurve",
        "fBribeScale",
        "fBribeSpeechcraftMult",
        "fBribeMoralityMult",
        "fBribeNPCLevelMult",
        "fIntimidateSpeechcraftCurve",
        "fIntimidateConfidenceMultCowardly",
        "fIntimidateConfidenceMultCautious",
        "fIntimidateConfidenceMultAverage",
        "fIntimidateConfidenceMultBrave",
        "fIntimidateConfidenceMultFoolhardy",
    ];

    pub fn from_world(world: &sky_world::World<'_>) -> SpeechSettings {
        let d = SpeechSettings::default();
        let raw = sky_world::settings::raw_settings(world, &Self::NAMES);
        let get = |i: usize, d: f32| {
            raw[i]
                .map(f32::from_le_bytes)
                .filter(|v| v.is_finite())
                .unwrap_or(d)
        };
        SpeechSettings {
            bribe_cost_curve: get(0, d.bribe_cost_curve),
            bribe_scale: get(1, d.bribe_scale),
            bribe_speech_mult: get(2, d.bribe_speech_mult),
            bribe_morality_mult: get(3, d.bribe_morality_mult),
            bribe_level_mult: get(4, d.bribe_level_mult),
            intimidate_speech_curve: get(5, d.intimidate_speech_curve),
            intimidate_confidence: [
                get(6, d.intimidate_confidence[0]),
                get(7, d.intimidate_confidence[1]),
                get(8, d.intimidate_confidence[2]),
                get(9, d.intimidate_confidence[3]),
                get(10, d.intimidate_confidence[4]),
            ],
        }
    }

    /// What it costs to bribe an NPC of `npc_level`, `npc_speech` and
    /// `morality` (before the perks and the rounding).
    pub fn bribe_cost(
        &self,
        npc_level: f32,
        npc_speech: f32,
        morality: f32,
        player_level: f32,
        player_speech: f32,
    ) -> f32 {
        let morality = morality * self.bribe_morality_mult + 1.0;
        let v = (npc_level * self.bribe_level_mult + player_level)
            - ((player_speech - npc_speech) - 100.0) * self.bribe_speech_mult;
        let cost = v.max(0.0).powf(self.bribe_cost_curve) * (self.bribe_scale * morality);
        if cost.is_finite() { cost.max(0.0) } else { 0.0 }
    }

    /// The player's scariness before the perks.
    pub fn player_scariness(&self, level: f32, player_speech: f32, npc_speech: f32) -> f32 {
        let a = (player_speech - npc_speech) / 100.0;
        let c = (1.0 + a.max(-1.0)).powf(self.intimidate_speech_curve);
        let s = level * c;
        if s.is_finite() { s } else { 0.0 }
    }

    /// The NPC's scariness; `confidence` is 0 (Cowardly) to 4 (Foolhardy),
    /// anything else reads as Average.
    pub fn npc_scariness(&self, level: f32, confidence: f32) -> f32 {
        let i = if (0.0..5.0).contains(&confidence) {
            confidence as usize
        } else {
            2
        };
        level * self.intimidate_confidence[i]
    }
}

/// What a save keeps of speech attempts ([`crate::RuntimeSnapshot::speech`]).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SpeechSnapshot {
    /// Actors marked as bribed by the player, sorted.
    pub bribed: Vec<GlobalFormId>,
    /// Actors marked as intimidated by the player, sorted.
    pub intimidated: Vec<GlobalFormId>,
}

impl SpeechSnapshot {
    /// Whether a save may hold this: what a decoder refuses. An actor
    /// listed twice in a list (they are sorted) and more than
    /// [`MAX_MARKED`] in one.
    /// [`crate::Runtime::restore`] drops what does not pass instead.
    pub fn check(&self) -> Result<(), String> {
        for (what, list) in [("bribed", &self.bribed), ("intimidated", &self.intimidated)] {
            if list.len() > MAX_MARKED {
                return Err(format!("{} actors {what}", list.len()));
            }
            if list.windows(2).any(|w| w[0] >= w[1]) {
                return Err(format!("an actor {what} twice"));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Default)]
pub(crate) struct SpeechData {
    settings: Option<SpeechSettings>,
    pub(crate) bribed: BTreeSet<GlobalFormId>,
    pub(crate) intimidated: BTreeSet<GlobalFormId>,
}

impl SpeechData {
    pub(crate) fn snapshot(&self) -> SpeechSnapshot {
        SpeechSnapshot {
            bribed: self.bribed.iter().copied().collect(),
            intimidated: self.intimidated.iter().copied().collect(),
        }
    }

    pub(crate) fn restore(&mut self, s: &SpeechSnapshot) {
        self.bribed = s.bribed.iter().take(MAX_MARKED).copied().collect();
        self.intimidated = s.intimidated.iter().take(MAX_MARKED).copied().collect();
    }

    /// An actor is gone: its marks go too.
    pub(crate) fn forget(&mut self, actor: GlobalFormId) {
        self.bribed.remove(&actor);
        self.intimidated.remove(&actor);
    }
}

impl State {
    fn speech_settings(&mut self) -> SpeechSettings {
        if let Some(s) = self.speech.settings {
            return s;
        }
        let s = SpeechSettings::from_world(&self.world);
        self.speech.settings = Some(s);
        s
    }

    /// `Actor.GetBribeAmount`: what the player pays `actor` (see the
    /// module docs).
    pub fn bribe_amount(&mut self, actor: GlobalFormId) -> u32 {
        let s = self.speech_settings();
        let player = self.player;
        let level = |st: &mut State, a| st.actor_level(a).unwrap_or(1) as f32;
        let speech = |st: &mut State, a| st.av_get(a, SPEECH).unwrap_or(15.0);
        let cost = s.bribe_cost(
            level(self, actor),
            speech(self, actor),
            self.av_get(actor, "morality").unwrap_or(0.0),
            level(self, player),
            speech(self, player),
        );
        let cost = self.perk_value(player, ep::MOD_BRIBE_AMOUNT, cost, [Some(actor), None]);
        cost.max(0.0).round().min(u32::MAX as f32) as u32
    }

    /// `GetBribeSuccess`: the player carries the bribe's cost.
    pub fn will_bribe_succeed(&mut self, actor: GlobalFormId) -> bool {
        let cost = self.bribe_amount(actor);
        let gold = self.gold_form();
        self.item_count(self.player, gold) >= cost
    }

    /// `Actor.WillIntimidateSucceed`, `GetIntimidateSuccess`.
    pub fn will_intimidate_succeed(&mut self, actor: GlobalFormId) -> bool {
        let s = self.speech_settings();
        let player = self.player;
        let level = |st: &mut State, a| st.actor_level(a).unwrap_or(1) as f32;
        let speech = |st: &mut State, a| st.av_get(a, SPEECH).unwrap_or(15.0);
        let ps = speech(self, player);
        let ns = speech(self, actor);
        let scary = s.player_scariness(level(self, player), ps, ns);
        let scary = self.perk_value(
            player,
            ep::MOD_PLAYER_INTIMIDATION,
            scary,
            [Some(actor), None],
        );
        let confidence = self.av_get(actor, "confidence").unwrap_or(2.0);
        let npc = s.npc_scariness(level(self, actor), confidence);
        npc <= scary
    }

    /// `SetBribed` (a new mark past [`MAX_MARKED`] is not kept).
    pub fn set_bribed(&mut self, actor: GlobalFormId, on: bool) {
        let set = &mut self.speech.bribed;
        if !on {
            set.remove(&actor);
        } else if set.len() < MAX_MARKED {
            set.insert(actor);
        }
    }

    /// `SetIntimidated`.
    pub fn set_intimidated(&mut self, actor: GlobalFormId, on: bool) {
        let set = &mut self.speech.intimidated;
        if !on {
            set.remove(&actor);
        } else if set.len() < MAX_MARKED {
            set.insert(actor);
        }
    }

    /// `IsBribed`, `IsBribedbyPlayer`.
    pub fn is_bribed(&self, actor: GlobalFormId) -> bool {
        self.speech.bribed.contains(&actor)
    }

    /// `IsIntimidated`, `IsIntimidatedbyPlayer`.
    pub fn is_intimidated(&self, actor: GlobalFormId) -> bool {
        self.speech.intimidated.contains(&actor)
    }
}

impl Runtime {
    /// `Actor.GetBribeAmount`: what the player would pay `actor` (see
    /// the module docs).
    pub fn bribe_amount(&mut self, actor: GlobalFormId) -> u32 {
        lock(&self.shared).bribe_amount(actor)
    }

    /// `GetBribeSuccess`: the player carries what bribing `actor` costs.
    pub fn will_bribe_succeed(&mut self, actor: GlobalFormId) -> bool {
        lock(&self.shared).will_bribe_succeed(actor)
    }

    /// `Actor.WillIntimidateSucceed`.
    pub fn will_intimidate_succeed(&mut self, actor: GlobalFormId) -> bool {
        lock(&self.shared).will_intimidate_succeed(actor)
    }

    /// `Actor.IsBribed`.
    pub fn is_bribed(&mut self, actor: GlobalFormId) -> bool {
        lock(&self.shared).is_bribed(actor)
    }

    /// `Actor.IsIntimidated`.
    pub fn is_intimidated(&mut self, actor: GlobalFormId) -> bool {
        lock(&self.shared).is_intimidated(actor)
    }

    /// `GetOffersServicesNow`: whether `actor` serves at this hour and
    /// place ([`crate::barter`]). None while the game has no clock.
    pub fn offers_services_now(&mut self, actor: GlobalFormId) -> Option<bool> {
        lock(&self.shared).offers_services_now(actor)
    }
}

// --------------------------------------------------------------- natives

type Res = Result<Value, String>;

fn this_actor(st: &mut State, c: &NativeCall<'_>) -> Result<GlobalFormId, String> {
    let id = this_ref(st, c)?;
    if st.is_actor(id) {
        Ok(id)
    } else {
        Err(format!("{id:?} is not an actor"))
    }
}

fn get_bribe_amount(st: &mut State, c: &NativeCall<'_>) -> Res {
    let a = this_actor(st, c)?;
    Ok(Value::Int(
        i32::try_from(st.bribe_amount(a)).unwrap_or(i32::MAX),
    ))
}

fn will_intimidate_succeed(st: &mut State, c: &NativeCall<'_>) -> Res {
    let a = this_actor(st, c)?;
    Ok(Value::Bool(st.will_intimidate_succeed(a)))
}

fn set_bribed(st: &mut State, c: &NativeCall<'_>) -> Res {
    let a = this_actor(st, c)?;
    st.set_bribed(a, boolean(c, 0, true));
    Ok(Value::None)
}

fn set_intimidated(st: &mut State, c: &NativeCall<'_>) -> Res {
    let a = this_actor(st, c)?;
    st.set_intimidated(a, boolean(c, 0, true));
    Ok(Value::None)
}

fn is_bribed(st: &mut State, c: &NativeCall<'_>) -> Res {
    let a = this_actor(st, c)?;
    Ok(Value::Bool(st.is_bribed(a)))
}

fn is_intimidated(st: &mut State, c: &NativeCall<'_>) -> Res {
    let a = this_actor(st, c)?;
    Ok(Value::Bool(st.is_intimidated(a)))
}

pub(crate) fn function(class: &str, name: &str) -> Option<Native> {
    Some(match (class, name) {
        ("Actor", "GetBribeAmount") => get_bribe_amount,
        ("Actor", "WillIntimidateSucceed") => will_intimidate_succeed,
        ("Actor", "SetBribed") => set_bribed,
        ("Actor", "SetIntimidated") => set_intimidated,
        ("Actor", "IsBribed") => is_bribed,
        ("Actor", "IsIntimidated") => is_intimidated,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s() -> SpeechSettings {
        SpeechSettings {
            bribe_cost_curve: 1.0,
            bribe_scale: 1.0,
            bribe_speech_mult: 0.1,
            bribe_morality_mult: 1.0,
            bribe_level_mult: 2.0,
            intimidate_speech_curve: 1.0,
            intimidate_confidence: [0.5, 0.75, 1.0, 1.25, 1.5],
        }
    }

    #[test]
    fn bribe_cost_follows_uesps_formula() {
        // morality = 1 * 1 + 1 = 2; v = 5 * 2 + 10 - (40 - 20 - 100) * 0.1 = 28
        // cost = 28 ^ 1 * (1 * 2) = 56.
        assert_eq!(s().bribe_cost(5.0, 20.0, 1.0, 10.0, 40.0), 56.0);
        // A better speaker pays less, a higher level pays more.
        assert!(s().bribe_cost(5.0, 20.0, 1.0, 10.0, 100.0) < 56.0);
        assert!(s().bribe_cost(5.0, 20.0, 1.0, 20.0, 40.0) > 56.0);
        // The curve and the scale: 28 ^ 2 * (0.5 * 2).
        let t = SpeechSettings {
            bribe_cost_curve: 2.0,
            bribe_scale: 0.5,
            ..s()
        };
        assert_eq!(t.bribe_cost(5.0, 20.0, 1.0, 10.0, 40.0), 784.0);
        // Never negative or not a number.
        assert_eq!(s().bribe_cost(0.0, 0.0, 0.0, 0.0, 1000.0), 0.0);
        let nan = SpeechSettings {
            bribe_cost_curve: f32::NAN,
            ..s()
        };
        assert_eq!(nan.bribe_cost(5.0, 20.0, 1.0, 10.0, 40.0), 0.0);
    }

    #[test]
    fn intimidation_compares_scariness() {
        let s = s();
        // Equal Speech: the player's level counts as is.
        assert_eq!(s.player_scariness(10.0, 30.0, 30.0), 10.0);
        // 50 points more Speech: half again; 100 less or worse: nothing.
        assert_eq!(s.player_scariness(10.0, 80.0, 30.0), 15.0);
        assert_eq!(s.player_scariness(10.0, 0.0, 100.0), 0.0);
        assert_eq!(s.player_scariness(10.0, 0.0, 500.0), 0.0);
        // The NPC's level through its confidence.
        assert_eq!(s.npc_scariness(10.0, 0.0), 5.0);
        assert_eq!(s.npc_scariness(10.0, 2.0), 10.0);
        assert_eq!(s.npc_scariness(10.0, 4.0), 15.0);
        // An unknown confidence reads as Average.
        assert_eq!(s.npc_scariness(10.0, 9.0), 10.0);
        assert_eq!(s.npc_scariness(10.0, -1.0), 10.0);
        // Success is "not more scary than the player".
        assert!(s.npc_scariness(10.0, 2.0) <= s.player_scariness(10.0, 30.0, 30.0));
        assert!(s.npc_scariness(10.0, 3.0) > s.player_scariness(10.0, 30.0, 30.0));
    }

    #[test]
    fn a_save_with_a_repeated_actor_is_refused() {
        let a = GlobalFormId::new(0, 0x10);
        let b = GlobalFormId::new(0, 0x11);
        let ok = SpeechSnapshot {
            bribed: vec![a, b],
            intimidated: vec![b],
        };
        assert!(ok.check().is_ok());
        let twice = SpeechSnapshot {
            bribed: vec![a, a],
            intimidated: vec![],
        };
        assert!(twice.check().is_err());
        let unsorted = SpeechSnapshot {
            bribed: vec![],
            intimidated: vec![b, a],
        };
        assert!(unsorted.check().is_err());
    }
}
