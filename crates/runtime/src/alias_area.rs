//! The candidates of "find matching reference in loaded area" (the alias
//! flag `0x20`; the Creation Kit's "In Loaded Area" on a Find Matching
//! Reference alias): the references the host has loaded, the player not
//! among them.
//!
//! TODO(unverified): that the player is no candidate. An inference from the
//! data of the five masters: none of their loaded-area aliases excludes him,
//! while aliases that search everywhere do (`GetIsID Player == 0`), and
//! many would always begin with him as the closest.
//!
//! With "Closest" the nearest match is taken, without it any of the matches,
//! by the runtime's own random numbers (CK wiki "Quest Alias Tab",
//! <https://ck.uesp.net/wiki/Quest_Alias_Tab>).
//!
//! The loaded area holds thousands of references and a quest may start every
//! few seconds (Survival Mode's `Survival_HeatSourceLocatorQuest`), so the
//! match conditions are not run on each. A condition the alias cannot do
//! without (alone, not one of an `OR` run, run on the candidate, "== 1")
//! narrows the list first: `IsInList` and `GetIsID` name the base forms, and
//! only an actor has a faction, a race or a voice type (`GetInFaction`,
//! `GetIsRace`, `GetIsVoiceType`), and a relationship with another actor
//! names the bases it can be (`alias_index.rs`): an actor with no relative
//! there leaves the ten relative aliases of `WIKill05` nothing to try. The
//! conditions then run as usual.

use std::collections::HashSet;

use sky_conditions::{Against, Cond, Param};
use sky_loadorder::GlobalFormId;
use sky_records::condition::{Operator, RunOn};

use crate::state::State;

const GET_IS_RACE: u16 = 69;
const GET_IN_FACTION: u16 = 71;
const GET_IS_ID: u16 = 72;
const IS_IN_LIST: u16 = 372;
const GET_IS_VOICE_TYPE: u16 = 426;

/// The conditions every candidate has to pass by themselves.
pub(crate) fn required(conditions: &[Cond]) -> impl Iterator<Item = &Cond> {
    conditions.iter().enumerate().filter_map(|(i, c)| {
        let alone = !c.or && (i == 0 || !conditions[i - 1].or);
        (alone
            && c.run_on == RunOn::Subject
            && !c.swap_subject_target
            && c.operator == Some(Operator::Equal)
            && c.against == Against::Float(1.0))
        .then_some(c)
    })
}

impl State {
    /// The loaded references `conditions` could pass for; nearest the player
    /// first with `closest`, else in a random order, so that the first that
    /// passes is any of those that would.
    pub(crate) fn loaded_candidates(
        &mut self,
        quest: GlobalFormId,
        conditions: &[Cond],
        closest: bool,
    ) -> Vec<GlobalFormId> {
        let mut actors_only = false;
        let mut forms: Option<HashSet<GlobalFormId>> = None;
        for c in required(conditions) {
            let Param::Form(Some(f)) = c.params[0] else {
                continue;
            };
            match c.function {
                GET_IS_RACE | GET_IN_FACTION | GET_IS_VOICE_TYPE => actors_only = true,
                IS_IN_LIST if forms.is_none() => {
                    forms = self.form_list(f).map(|l| l.into_iter().collect());
                }
                GET_IS_ID if forms.is_none() => forms = Some(HashSet::from([f])),
                _ => {}
            }
        }
        let related = self.relationship_bases(quest, conditions);
        if related.as_ref().is_some_and(Vec::is_empty) {
            return Vec::new();
        }
        let player = self.player;
        let origin = self.reference(player).map(|r| r.position);
        let loaded: Vec<_> = self.loaded_refs.iter().copied().collect();
        let mut found = Vec::with_capacity(loaded.len().min(256));
        for id in loaded {
            if id == player {
                continue;
            }
            let Some(r) = self.reference(id) else {
                continue;
            };
            if actors_only && r.signature != *b"ACHR" {
                continue;
            }
            if let Some(bases) = &related
                && !r.base.is_some_and(|b| bases.binary_search(&b).is_ok())
            {
                continue;
            }
            if let Some(forms) = &forms
                && !forms.contains(&id)
                && !r.base.is_some_and(|b| forms.contains(&b))
            {
                continue;
            }
            let distance: f32 = match origin {
                Some(o) if closest => (0..3).map(|i| (r.position[i] - o[i]).powi(2)).sum(),
                _ => 0.0,
            };
            // A position that is no number (a hostile save) is far.
            let distance = if distance.is_nan() {
                f32::INFINITY
            } else {
                distance
            };
            found.push((distance, id));
        }
        // The set they came from has no order of its own.
        found.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        if !closest {
            for i in (1..found.len()).rev() {
                let j = self.next_random() % (i as u64 + 1);
                found.swap(i, j as usize);
            }
        }
        found.into_iter().map(|(_, id)| id).collect()
    }
}
