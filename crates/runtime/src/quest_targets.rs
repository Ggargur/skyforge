//! The targets of the tracked quests: what the compass points at.
//!
//! A target (`QSTA` of an objective) counts while its quest runs and is
//! tracked, the objective is displayed and neither completed nor failed,
//! the alias holds a reference that is not the player, not disabled, and the
//! target's conditions pass. For an item someone or something carries, the
//! target is the carrier (none while the player has it). Conditions run with
//! the alias's reference as subject and the player as target: the game's
//! files ask things like `GetDead` of the subject.
//!
//! Nothing here is saved: it follows from the quests and aliases.
//!
//! The conditions are the target reference's (CK wiki "Quest Objectives
//! Tab", which also has none run on a Target).
//!
//! That the marker of a carried item is on its carrier follows the game's
//! data: objective 10 of `MS13` has one target, the claw Arvel carries
//! (UESP "Skyrim:The Golden Claw"). TODO(unverified): that a disabled
//! reference has no marker.

use sky_conditions::Subjects;
use sky_loadorder::GlobalFormId;

use crate::Runtime;
use crate::natives::lock;
use crate::state::State;

/// Targets listed at most.
pub const MAX_QUEST_TARGETS: usize = 64;

/// One place to point at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestTarget {
    pub reference: GlobalFormId,
    /// The way to it does not try to go round locked doors.
    pub ignores_locks: bool,
    /// The objectives it is a target of: each quest and objective index.
    pub of: Vec<(GlobalFormId, u16)>,
}

impl State {
    /// Whose inventory the reference `r` is in: none, or `Some(None)`
    /// when its holder no longer has one of it.
    fn carrier(&mut self, r: GlobalFormId) -> Option<Option<GlobalFormId>> {
        let holder = *self.inventories.held.get(&r)?;
        let form = self.reference(r).and_then(|s| s.base);
        Some(
            form.filter(|&f| self.item_count(holder, f) > 0)
                .map(|_| holder),
        )
    }
}

impl Runtime {
    /// The targets of the tracked quests, each reference once, in quest
    /// order.
    pub fn quest_targets(&mut self) -> Vec<QuestTarget> {
        let st = lock(&self.shared);
        let mut quests: Vec<_> = st
            .quests
            .iter()
            .filter(|(_, q)| q.active)
            .map(|(&id, _)| id)
            .collect();
        drop(st);
        quests.sort_unstable();
        self.targets_of(&quests, None)
    }

    /// The targets of one objective, its quest tracked or not.
    pub fn objective_targets(&mut self, quest: GlobalFormId, objective: u16) -> Vec<QuestTarget> {
        self.targets_of(&[quest], Some(objective))
    }

    fn targets_of(&mut self, quests: &[GlobalFormId], only: Option<u16>) -> Vec<QuestTarget> {
        let mut st = lock(&self.shared);
        let player = st.player;
        let mut out: Vec<QuestTarget> = Vec::new();
        'quests: for &quest in quests {
            if !st.quests.get(&quest).is_some_and(|q| q.running) {
                continue;
            }
            let Some(def) = st.quest_def(quest) else {
                continue;
            };
            for t in &def.targets {
                if out.len() == MAX_QUEST_TARGETS {
                    break 'quests;
                }
                if only.is_some_and(|o| o != t.objective) {
                    continue;
                }
                let shown = st.quest_state(quest).objectives.get(&t.objective);
                if !shown.is_some_and(|o| o.displayed && !o.completed && !o.failed) {
                    continue;
                }
                let Some(reference) = st
                    .alias_slot(quest, t.alias)
                    .and_then(|i| st.aliases[i].filled)
                else {
                    continue;
                };
                let who = Subjects {
                    subject: Some(reference),
                    target: Some(player),
                };
                // Carried, it is where its carrier is. The player's
                // own things, and one taken out of a holder for good,
                // have no marker.
                let at = match st.carrier(reference) {
                    None => reference,
                    Some(Some(holder)) => holder,
                    Some(None) => continue,
                };
                if at == player
                    || st.is_disabled(at)
                    || !st.evaluate_for(quest, &t.conditions, who, Some(&self.vm))
                {
                    continue;
                }
                let of = (quest, t.objective);
                match out.iter_mut().find(|o| o.reference == at) {
                    Some(o) => {
                        o.ignores_locks |= t.ignores_locks;
                        if !o.of.contains(&of) {
                            o.of.push(of);
                        }
                    }
                    None => out.push(QuestTarget {
                        reference: at,
                        ignores_locks: t.ignores_locks,
                        of: vec![of],
                    }),
                }
            }
        }
        out
    }
}
