//! An actor that comes up to the player and opens the conversation itself
//! (a `ForceGreet` package; CK wiki "ForceGreet (Procedure)"): the host
//! names it and its topic, and the conversation opens with that topic
//! ([`State::greeting`]), the way an arrest's does.

use sky_loadorder::GlobalFormId;
use sky_papyrus::Vm;

use crate::natives::lock;
use crate::runtime::Runtime;
use crate::scenes::ActionKind;
use crate::state::State;
use sky_records::dialogue::SUBTYPE_HELLO;

/// What an actor opens a conversation with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpeningTopic {
    Topic(GlobalFormId),
    /// Every topic of a subtype (`HELO`).
    Subtype([u8; 4]),
}

impl State {
    /// The response `speaker` would open with for `opening`, when it has
    /// one.
    pub(crate) fn opening_info(
        &mut self,
        opening: OpeningTopic,
        speaker: GlobalFormId,
        vm: Option<&Vm>,
    ) -> Option<(GlobalFormId, GlobalFormId)> {
        match opening {
            OpeningTopic::Topic(t) => self.valid_info(t, speaker, vm).map(|i| (t, i)),
            // A hello asked for is the greeting: a blocking branch's
            // start comes before it (CK wiki "Dialogue Branch"), as
            // Irileth's does in Dragonsreach.
            OpeningTopic::Subtype(s) if s == SUBTYPE_HELLO => {
                (self.blocking(speaker, vm)).or_else(|| self.subtype_info(s, speaker, vm))
            }
            OpeningTopic::Subtype(s) => self.subtype_info(s, speaker, vm),
        }
    }

    /// Whether the phase a playing scene is in has something for the alias
    /// that holds `actor` to do: a line, a package or a timer. Then the
    /// scene holds it. One whose actions come in other phases, or that
    /// only turns its head meanwhile, is free: the Greybeards' scene at
    /// High Hrothgar waits in its first phase, Arngeir facing the player,
    /// for the talk his `ForceGreet` opens. TODO(unverified): the
    /// original's rule.
    fn scene_holds(&mut self, actor: GlobalFormId) -> bool {
        // With the aliases each began without, which it does not hold.
        let playing: Vec<_> = (self.scenes.playing.iter())
            .map(|(&id, p)| (id, p.phase, p.without.clone()))
            .collect();
        playing.into_iter().any(|(id, phase, without)| {
            let Some(def) = self.scene_def(id) else {
                return false;
            };
            let Some(quest) = def.quest else {
                return false;
            };
            def.actions.iter().any(|a| {
                (a.start..=a.end).contains(&phase)
                    && !matches!(&a.kind, ActionKind::Skipped)
                    && !without.contains(&a.alias)
                    && u32::try_from(a.alias).is_ok_and(|alias| {
                        self.alias_slot(quest, alias)
                            .is_some_and(|i| self.aliases[i].filled == Some(actor))
                    })
            })
        })
    }
}

impl Runtime {
    /// `speaker` comes to open a conversation with a topic (None: nobody
    /// does). Not saved: the host asks again from what runs.
    pub fn set_opening(&mut self, opening: Option<(GlobalFormId, OpeningTopic)>) {
        lock(&self.shared).dialogue.opening = opening;
    }

    /// Whether `speaker` has something to say for `topic` now.
    pub fn can_open_with(&mut self, speaker: GlobalFormId, topic: OpeningTopic) -> bool {
        lock(&self.shared)
            .opening_info(topic, speaker, Some(&self.vm))
            .is_some()
    }

    /// Whether the conversation that is on, or the last one, had a
    /// response of `topic`.
    pub fn conversation_said(&self, topic: GlobalFormId) -> bool {
        lock(&self.shared).dialogue.conversation.contains(&topic)
    }

    /// Whether a playing scene holds `actor`.
    pub fn scene_holds(&mut self, actor: GlobalFormId) -> bool {
        lock(&self.shared).scene_holds(actor)
    }
}
