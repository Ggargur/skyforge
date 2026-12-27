//! What the player is told of quests: started, completed, failed, and each
//! objective displayed, completed or failed, as [`Message::Quest`]; and the
//! quest followed from the start.
//!
//! Only a quest the journal lists is announced: one with a name and
//! objectives, or of the type Miscellaneous (CK wiki "Quest Data Tab":
//! others never show their name). A miscellaneous one has objectives only.
//! It starts, for the player, with the first objective displayed (CK wiki
//! "Bethesda Tutorial Quest Objectives"), and its end is announced if it
//! ever did. An objective's completion or failure is announced while it is
//! displayed; one failed after it was completed is not (CK wiki
//! "FailAllObjectives - Quest").
//!
//! A quest that starts so becomes the active one when no other is (UESP
//! "Skyrim:First Time Players": "if you have no active quest when you
//! receive a new quest"). Only then: what the player chose in the journal
//! stands.
//!
//! Messages are not saved, and a load drops those not yet taken: nothing is
//! announced again.
//!
//! TODO(unverified): that a miscellaneous objective becomes active as a
//! quest does; that an objective both completed and failed, or displayed
//! already completed, is said no more than here.

use sky_loadorder::GlobalFormId;

use crate::state::{Message, State};

/// The `QUST` type of miscellaneous quests (UESP "Skyrim Mod:Mod File
/// Format/QUST").
const MISCELLANEOUS: u32 = 6;

/// One thing to tell the player.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuestNotice {
    Started(GlobalFormId),
    Completed(GlobalFormId),
    Failed(GlobalFormId),
    Objective {
        quest: GlobalFormId,
        index: u16,
        change: ObjectiveChange,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectiveChange {
    Displayed,
    Completed,
    Failed,
}

impl State {
    /// Changes an objective's flags and announces what that means;
    /// `again` announces a displayed one once more.
    pub(crate) fn change_objective(
        &mut self,
        quest: GlobalFormId,
        index: u16,
        again: bool,
        change: impl FnOnce(&mut crate::quest::ObjectiveState),
    ) {
        let started = self.has_shown(quest);
        let o = self.quest_state(quest).objectives.entry(index).or_default();
        let old = *o;
        change(o);
        o.shown |= o.displayed;
        let new = *o;
        if !new.displayed {
            return;
        }
        let Some(def) = self.quest_def(quest) else {
            return;
        };
        let misc = def.data.quest_type == MISCELLANEOUS;
        if !(misc || def.named) || !def.objectives.contains(&index) {
            return;
        }
        let over = new.completed || new.failed;
        let what = if (!old.displayed || again) && !over {
            ObjectiveChange::Displayed
        } else if new.completed && !old.completed {
            ObjectiveChange::Completed
        } else if new.failed && !old.failed && !new.completed {
            ObjectiveChange::Failed
        } else {
            return;
        };
        if !started && what == ObjectiveChange::Displayed {
            if !misc {
                self.push_message(Message::Quest(QuestNotice::Started(quest)));
            }
            self.follow_if_none(quest);
        }
        self.push_message(Message::Quest(QuestNotice::Objective {
            quest,
            index,
            change: what,
        }));
    }

    /// Whether an objective was displayed in this run (a save from before
    /// `shown` was kept has the displayed ones).
    fn has_shown(&mut self, quest: GlobalFormId) -> bool {
        let def = self.quest_def(quest);
        let objectives = &self.quest_state(quest).objectives;
        // One the record does not define was never on screen.
        objectives.iter().any(|(i, o)| {
            (o.shown || o.displayed) && def.as_ref().is_none_or(|d| d.objectives.contains(i))
        })
    }

    /// Makes `quest` the active one when no running, unfinished quest is.
    fn follow_if_none(&mut self, quest: GlobalFormId) {
        let followed = self
            .quests
            .values()
            .any(|q| q.active && q.running && !q.completed && !q.failed);
        if !followed {
            self.set_quest_active(quest, true);
        }
    }

    /// Announces the end of a quest that was announced.
    pub(crate) fn announce_end(&mut self, quest: GlobalFormId, failed: bool) {
        let shown = self.has_shown(quest);
        let listed = self
            .quest_def(quest)
            .is_some_and(|d| d.named && d.data.quest_type != MISCELLANEOUS);
        if shown && listed {
            let notice = if failed {
                QuestNotice::Failed(quest)
            } else {
                QuestNotice::Completed(quest)
            };
            self.push_message(Message::Quest(notice));
        }
    }

    /// A stage's "fail quest" entry.
    pub(crate) fn fail_quest(&mut self, quest: GlobalFormId) {
        if !std::mem::replace(&mut self.quest_state(quest).failed, true) {
            self.announce_end(quest, true);
        }
    }
}
