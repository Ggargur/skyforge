//! The targets of the tracked quests: what the compass points at.
//!
//! A target (`QSTA` of an objective) counts while its quest runs and is
//! tracked, the objective is displayed and neither completed nor failed,
//! the alias holds a reference that is not the player, not disabled (nor in
//! an inventory), and the target's conditions pass. Conditions run with the
//! alias's reference as subject and the player as target: the game's files
//! ask things like `GetDead` of the subject.
//!
//! Nothing here is saved: it follows from the quests and aliases.
//!
//! The conditions are the target reference's (CK wiki "Quest Objectives
//! Tab", which also has none run on a Target).
//!
//! TODO(unverified): that a disabled reference has no marker, and what the game shows for a
//! reference carried by an actor or a container (here nothing).

use sky_conditions::Subjects;
use sky_loadorder::GlobalFormId;

use crate::Runtime;
use crate::natives::lock;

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
                if reference == player
                    || st.is_disabled(reference)
                    || !st.evaluate_for(quest, &t.conditions, who, Some(&self.vm))
                {
                    continue;
                }
                let of = (quest, t.objective);
                match out.iter_mut().find(|o| o.reference == reference) {
                    Some(o) => {
                        o.ignores_locks |= t.ignores_locks;
                        if !o.of.contains(&of) {
                            o.of.push(of);
                        }
                    }
                    None => out.push(QuestTarget {
                        reference,
                        ignores_locks: t.ignores_locks,
                        of: vec![of],
                    }),
                }
            }
        }
        out
    }
}
