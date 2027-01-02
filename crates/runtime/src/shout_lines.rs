//! The words of a shout, spoken (#516).
//!
//! The masters keep them as dialogue of the quest `VoicePowers` and of the
//! DLCs', in four subtypes. The CK wiki ("Combat Tab",
//! <https://ck.uesp.net/wiki/Combat_Tab>, "Voice Power Related") says which
//! is said when:
//!
//! | subtype | said | when |
//! |---|---|---|
//! | `VPSS` | the word (`Fus!`) | a shout of one word goes |
//! | `VPSL` | the first word (`Fus...`) | at the inhale of a longer one |
//! | `VPES` | the second (`Ro!`) | a shout of two words goes |
//! | `VPEL` | the last two (`Ro Dah!`) | a shout of three goes |
//!
//! Their responses are conditioned on the speaker's voice type, on
//! factions and on `GetEquippedShout`, which answers for the shout being
//! said even when it is not in the voice slot (a package names a shout its
//! actor does not hold; a dragon's breaths are in no slot).
//! TODO(unverified): that the original equips it for that moment, and the
//! moment of the inhale's word: here the player's is said once the key has
//! been held for a second word, an NPC's as it starts to aim.

use sky_loadorder::GlobalFormId;
use sky_records::dialogue::{
    SUBTYPE_VOICE_END_LONG, SUBTYPE_VOICE_END_SHORT, SUBTYPE_VOICE_START_LONG,
    SUBTYPE_VOICE_START_SHORT,
};

use crate::dialogue::{SayFor, SayStage};
use crate::natives::lock;

/// The subtype said at the inhale (`breath`) or as a shout of `words`
/// goes; None where nothing is said.
pub fn word_subtype(words: usize, breath: bool) -> Option<[u8; 4]> {
    Some(match (words, breath) {
        (0, _) | (1, true) => return None,
        (_, true) => SUBTYPE_VOICE_START_LONG,
        (1, false) => SUBTYPE_VOICE_START_SHORT,
        (2, false) => SUBTYPE_VOICE_END_SHORT,
        (_, false) => SUBTYPE_VOICE_END_LONG,
    })
}

impl crate::Runtime {
    /// `shouter` says its part of the `words` words of `shout`: the first
    /// at the inhale (`breath`), the rest as it goes. The line is said like
    /// any other ([`crate::Runtime::take_say_requests`]); nothing when the
    /// data has none for this voice.
    pub fn say_shout(
        &self,
        shouter: GlobalFormId,
        shout: GlobalFormId,
        words: usize,
        breath: bool,
    ) {
        let Some(subtype) = word_subtype(words, breath) else {
            return;
        };
        let mut st = lock(&self.shared);
        st.dialogue.shouting = Some((shouter, shout));
        if let Some((topic, _)) = st.subtype_info(subtype, shouter, Some(&self.vm)) {
            // Its own line gives way to the words.
            st.dialogue.drop_own_requests(shouter);
            let stage = SayStage {
                shout: true,
                ..SayStage::default()
            };
            if let Some(id) = st.queue_say_staged(shouter, topic, SayFor::Shout, stage) {
                st.dialogue.shout_requests.insert(id, shout);
            }
        }
        st.dialogue.shouting = None;
        if !breath && shouter == st.player {
            st.remark_on(crate::remarks::Deed::Shout);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as_many_words_are_said_as_the_shout_uses() {
        assert_eq!(word_subtype(1, true), None);
        assert_eq!(word_subtype(1, false), Some(*b"VPSS"));
        assert_eq!(word_subtype(2, true), Some(*b"VPSL"));
        assert_eq!(word_subtype(2, false), Some(*b"VPES"));
        assert_eq!(word_subtype(3, true), Some(*b"VPSL"));
        assert_eq!(word_subtype(3, false), Some(*b"VPEL"));
        assert_eq!(word_subtype(0, false), None);
    }
}
