//! Fewer candidates for "find matching reference": an alias that may match
//! anything placed (`conditions::needed_factions` names no faction) had its
//! conditions run on every persistent reference, over 60000 of them, once
//! per alias and per try of a quest: up to 60 ms for one story event.
//!
//! A condition the alias cannot do without ([`alias_area::required`]) names
//! the only references that can pass, from what a reference's record says
//! and nothing changes: its base (`GetIsID`, `IsInList`), its location ref
//! types (`HasRefType`), its editor location (`GetIsEditorLocAlias`).
//! A relationship with another actor names them too (`HasFamilyRelationship`,
//! `HasAssociationType`, and a `GetRelationshipRank` that an acquaintance,
//! rank 0, fails): only one a `RELA` or a script's rank relates to that actor
//! can pass. The relative, friend and enemy aliases of the story manager's
//! quests are such (`WIKill01` has 22). Such a condition may be one of an `OR`
//! run when every other of the run is one too.
//!
//! `GetGlobalValue` asks nothing of the candidate, whatever it compares
//! with: when a lone one fails, none passes. The list is only shortened and
//! keeps its FormID order, so the candidate taken is the one the full list
//! gives; the conditions still run on each. A list with `GetRandomPercent`
//! is left whole: every candidate tried draws a number.

use std::collections::HashMap;
use std::sync::Arc;

use sky_conditions::{Against, Cond, Param};
use sky_loadorder::GlobalFormId;

use crate::alias_area::required;
use crate::state::State;
use sky_records::condition::{Operator, RunOn};
use sky_records::quest::AliasKind;

const GET_IS_ID: u16 = 72;
const GET_GLOBAL_VALUE: u16 = 74;
const GET_RANDOM_PERCENT: u16 = 77;
const HAS_ASSOCIATION_TYPE: u16 = 258;
const HAS_FAMILY_RELATIONSHIP: u16 = 259;
const IS_IN_LIST: u16 = 372;
const GET_RELATIONSHIP_RANK: u16 = 403;
const HAS_REF_TYPE: u16 = 561;
const GET_IS_EDITOR_LOC_ALIAS: u16 = 567;

type ByForm = HashMap<GlobalFormId, Vec<GlobalFormId>>;

/// The persistent references by what their records say, each list in
/// FormID order. Records do not change, so it is built once and kept
/// through loads of saves.
#[derive(Default)]
pub(crate) struct RefIndex {
    base: ByForm,
    pub(crate) ref_type: ByForm,
    editor_location: ByForm,
}

impl State {
    pub(crate) fn ref_index(&mut self) -> Arc<RefIndex> {
        if let Some(i) = &self.lookups.ref_index {
            return i.clone();
        }
        let mut index = RefIndex::default();
        for &id in self.persistent_refs().iter() {
            let Some(r) = self.reference(id) else {
                continue;
            };
            if let Some(b) = r.base {
                index.base.entry(b).or_default().push(id);
            }
            for &t in &r.ref_types {
                let of = index.ref_type.entry(t).or_default();
                // A record that names a type twice.
                if of.last() != Some(&id) {
                    of.push(id);
                }
            }
            if let Some(l) = r.editor_location {
                index.editor_location.entry(l).or_default().push(id);
            }
        }
        let index = Arc::new(index);
        self.lookups.ref_index = Some(index.clone());
        index
    }

    /// The persistent references that could pass `conditions` of `quest`,
    /// in FormID order; None when nothing narrows them.
    pub(crate) fn narrowed_refs(
        &mut self,
        quest: GlobalFormId,
        conditions: &[Cond],
    ) -> Option<Vec<GlobalFormId>> {
        if self.lookups.scan_all || conditions.iter().any(|c| c.function == GET_RANDOM_PERCENT) {
            return None;
        }
        let player = self.player;
        for (i, c) in conditions.iter().enumerate() {
            let alone = !c.or && (i == 0 || !conditions[i - 1].or);
            if alone
                && c.function == GET_GLOBAL_VALUE
                && !self.evaluate(quest, std::slice::from_ref(c), Some(player), None)
            {
                return Some(Vec::new());
            }
        }
        let mut best: Option<Vec<GlobalFormId>> = None;
        for c in required(conditions) {
            let found = match (c.function, &c.params[0]) {
                (GET_IS_ID, &Param::Form(Some(f))) => self.refs_of_forms(&[f]),
                (IS_IN_LIST, &Param::Form(Some(f))) => {
                    let list = self.form_list(f).unwrap_or_default();
                    self.refs_of_forms(&list)
                }
                (HAS_REF_TYPE, &Param::Form(Some(t))) => self
                    .ref_index()
                    .ref_type
                    .get(&t)
                    .cloned()
                    .unwrap_or_default(),
                (GET_IS_EDITOR_LOC_ALIAS, &Param::Alias(a) | &Param::Number(a)) => {
                    self.refs_within_alias(quest, a)
                }
                _ => continue,
            };
            if best.as_ref().is_none_or(|b| found.len() < b.len()) {
                best = Some(found);
            }
        }
        if let Some(bases) = self.relationship_bases(quest, conditions) {
            let found = self.refs_of_forms(&bases);
            if best.as_ref().is_none_or(|b| found.len() < b.len()) {
                best = Some(found);
            }
        }
        best
    }

    /// The bases a candidate must be one of for the relationships
    /// `conditions` of `quest` ask for (the `OR` run that leaves the fewest);
    /// None when no run asks for one.
    pub(crate) fn relationship_bases(
        &mut self,
        quest: GlobalFormId,
        conditions: &[Cond],
    ) -> Option<Vec<GlobalFormId>> {
        if self.lookups.scan_all {
            return None;
        }
        let runs = conditions.split_inclusive(|c| !c.or);
        runs.filter_map(|run| {
            let mut bases = Vec::new();
            for c in run {
                bases.extend(self.related_bases(quest, c)?);
            }
            bases.sort_unstable();
            bases.dedup();
            Some(bases)
        })
        .min_by_key(Vec::len)
    }

    /// The bases of the actors that could pass `c`, when it asks the
    /// candidate for a relationship with another actor.
    fn related_bases(&mut self, quest: GlobalFormId, c: &Cond) -> Option<Vec<GlobalFormId>> {
        let wanted = match c.function {
            HAS_ASSOCIATION_TYPE | HAS_FAMILY_RELATIONSHIP => {
                c.operator == Some(Operator::Equal) && c.against == Against::Float(1.0)
            }
            GET_RELATIONSHIP_RANK => match (c.operator, &c.against) {
                (Some(op), &Against::Float(x)) => !op.compare(0.0, x),
                _ => false,
            },
            _ => false,
        };
        if !wanted || c.run_on != RunOn::Subject || c.swap_subject_target {
            return None;
        }
        let other = match c.params[0] {
            Param::Form(f) => f,
            Param::Alias(a) => u32::try_from(a)
                .ok()
                .and_then(|a| self.alias_slot(quest, a))
                .and_then(|s| self.aliases.get(s))
                .filter(|a| a.kind == AliasKind::Reference)
                .and_then(|a| a.filled),
            _ => return None,
        };
        // No actor there: nothing is related to it, and none passes.
        let Some(base) = other.and_then(|o| self.npc_base(o)) else {
            return Some(Vec::new());
        };
        Some(match (c.function, &c.params[1]) {
            (GET_RELATIONSHIP_RANK, _) => self.related(base, |_| true, true),
            (HAS_FAMILY_RELATIONSHIP, _) => self.related(base, |b| b.family, false),
            (_, &Param::Form(Some(t))) => self.related(base, |b| b.association == Some(t), false),
            // A null association type: left to the condition.
            _ => return None,
        })
    }

    /// The persistent references that are one of `forms` or have it as
    /// their base.
    fn refs_of_forms(&mut self, forms: &[GlobalFormId]) -> Vec<GlobalFormId> {
        let index = self.ref_index();
        let all = self.persistent_refs();
        let mut out = Vec::new();
        for f in forms {
            if all.binary_search(f).is_ok() {
                out.push(*f);
            }
            out.extend(index.base.get(f).into_iter().flatten());
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// The persistent references whose editor location is the location of
    /// alias `alias` of `quest` or lies in it; none while it is empty.
    fn refs_within_alias(&mut self, quest: GlobalFormId, alias: i32) -> Vec<GlobalFormId> {
        let target = u32::try_from(alias)
            .ok()
            .and_then(|a| self.alias_slot(quest, a))
            .and_then(|s| self.aliases.get(s))
            .filter(|a| a.kind == AliasKind::Location)
            .and_then(|a| a.filled);
        let Some(target) = target else {
            return Vec::new();
        };
        let index = self.ref_index();
        let mut out = Vec::new();
        for (&location, refs) in &index.editor_location {
            if self.location_within(location, target) {
                out.extend(refs);
            }
        }
        out.sort_unstable();
        out
    }
}
