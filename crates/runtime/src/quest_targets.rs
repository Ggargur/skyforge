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
//! TODO(unverified): the subject and target of the conditions, that a
//! disabled reference has no marker, and what the game shows for a
//! reference carried by an actor or a container (here nothing).

use sky_conditions::Subjects;
use sky_loadorder::GlobalFormId;

use crate::Runtime;
use crate::natives::lock;

/// Targets listed at most.
pub const MAX_QUEST_TARGETS: usize = 64;

/// One place to point at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuestTarget {
    pub reference: GlobalFormId,
    /// The way to it does not try to go round locked doors.
    pub ignores_locks: bool,
}

impl Runtime {
    /// The targets of the tracked quests, each reference once, in quest
    /// order.
    pub fn quest_targets(&mut self) -> Vec<QuestTarget> {
        let mut st = lock(&self.shared);
        let mut quests: Vec<_> = st
            .quests
            .iter()
            .filter(|(_, q)| q.running && q.active)
            .map(|(&id, _)| id)
            .collect();
        quests.sort_unstable();
        let player = st.player;
        let mut out: Vec<QuestTarget> = Vec::new();
        for quest in quests {
            let Some(def) = st.quest_def(quest) else {
                continue;
            };
            for t in &def.targets {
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
                    || !st.evaluate_for(quest, &t.conditions, who, None)
                {
                    continue;
                }
                match out.iter_mut().find(|o| o.reference == reference) {
                    Some(o) => o.ignores_locks |= t.ignores_locks,
                    None => out.push(QuestTarget {
                        reference,
                        ignores_locks: t.ignores_locks,
                    }),
                }
            }
        }
        out.truncate(MAX_QUEST_TARGETS);
        out
    }
}
