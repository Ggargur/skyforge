//! Bodies found (#516): someone who sees a fresh corpse sends the story
//! event `DEAD` (CK wiki "Dead Body",
//! <https://ck.uesp.net/wiki/Dead_Body>: the finder, the dead one and the
//! location) and, when its package has "Greet corpse behavior" (CK wiki
//! "Package Flags"), says a `NOTI` line about it. Who sees what is the
//! host's to say ([`crate::Runtime::body_found`]).
//!
//! The line's conditions run on the target ask the corpse. Only those who
//! died in this session are found, once: the list is not saved.
//! TODO(unverified): what the original keeps of the bodies it has noticed,
//! and whether one dead before the game loaded is found again.

use sky_loadorder::GlobalFormId;
use sky_records::dialogue::SUBTYPE_NOTICE_CORPSE;
use sky_records::package::interrupt;

use crate::dialogue::{SayFor, SayStage};
use crate::natives::lock;
use crate::state::State;
use crate::story_events::EVENT_DEAD;

/// Bodies waiting to be found, at most; the oldest gives way.
const MAX_BODIES: usize = 32;

impl State {
    /// `actor` died by `killer`: its body waits to be found.
    pub(crate) fn body_fell(&mut self, actor: GlobalFormId, killer: Option<GlobalFormId>) {
        // People's bodies only: the masters' generic corpse lines ask
        // `ActorTypeNPC` of the dead one. TODO(unverified): what the
        // original makes of a dead creature.
        let person = GlobalFormId::new(0, crate::crafting::KW_ACTOR_TYPE_NPC);
        if actor == self.player || !self.has_keyword(actor, person) {
            return;
        }
        let bodies = &mut self.ambient.bodies;
        bodies.retain(|b| b.0 != actor);
        if bodies.len() >= MAX_BODIES {
            bodies.remove(0);
        }
        bodies.push((actor, killer));
    }

    fn corpse_line(&mut self, finder: GlobalFormId, body: GlobalFormId) {
        if self.dialogue.with.is_some() || self.dialogue.speaks_a_line(finder) {
            return;
        }
        self.dialogue.about = Some(body);
        let found = self.subtype_info(SUBTYPE_NOTICE_CORPSE, finder, None);
        self.dialogue.about = None;
        let Some((topic, _)) = found else { return };
        let stage = SayStage {
            target: Some(body),
            ..SayStage::default()
        };
        if let Some(id) = self.queue_say_staged(finder, topic, SayFor::Ambient(finder), stage) {
            self.dialogue.body_requests.insert(id, body);
            self.ambient.speaking.insert(finder);
        }
    }
}

impl crate::Runtime {
    /// The bodies nobody has found, with who killed each.
    pub fn unfound_bodies(&mut self) -> Vec<(GlobalFormId, Option<GlobalFormId>)> {
        let mut st = lock(&self.shared);
        if st.ambient.bodies.is_empty() {
            return Vec::new();
        }
        // One brought back to life or taken away is nobody's find.
        let mut bodies = std::mem::take(&mut st.ambient.bodies);
        bodies.retain(|&(b, _)| {
            st.is_dead(b) == Some(true) && !st.is_disabled(b)
        });
        st.ambient.bodies.clone_from(&bodies);
        bodies
    }

    /// `finder` saw `body`. True when its package has it look into it.
    pub fn body_found(&mut self, finder: GlobalFormId, body: GlobalFormId) -> bool {
        let mut st = lock(&self.shared);
        let before = st.ambient.bodies.len();
        st.ambient.bodies.retain(|b| b.0 != body);
        if st.ambient.bodies.len() == before {
            return false;
        }
        st.tell(EVENT_DEAD, |st, e| {
            e.refs = [Some(finder), Some(body)];
            e.locations[0] = st.current_location(body);
        });
        let minds = st.package_allows(finder, interrupt::GREET_CORPSE);
        if minds {
            st.corpse_line(finder, body);
        }
        minds
    }
}
