//! The torch in the player's hand burns down, and those the game has
//! others hold: theirs do not burn (UESP "Skyrim:Followers").
//!
//! A `LIGH`'s time is how long a carried light lasts (CK wiki "Light",
//! <https://ck.uesp.net/wiki/Light>: 240 seconds for `Torch01`), and one
//! put away and equipped again starts over (UESP "Skyrim:Torch",
//! <https://en.uesp.net/wiki/Skyrim:Torch>).
//!
//! TODO(unverified): the seconds run only while the torch is in hand with
//! the weapons out, and a torch burned out is one fewer, the next of the
//! stack going on in its place. Only the player's burns (UESP: a
//! follower's never does).

use std::collections::BTreeMap;

use sky_loadorder::GlobalFormId;

use crate::Runtime;
use crate::natives::lock;

/// The longest a torch burns, in seconds, whatever its record says.
pub const MAX_BURN: f32 = 86_400.0;

/// Whether a save may hold `burned` seconds of a torch.
pub fn check(burned: f32) -> Result<(), String> {
    if (0.0..=MAX_BURN).contains(&burned) {
        Ok(())
    } else {
        Err(format!("{burned} seconds of a torch"))
    }
}

impl Runtime {
    /// `dt` seconds of the player's torch, which lasts `time`. True when
    /// it burned out: the caller takes it from the inventory. A time of
    /// nothing or less never burns out.
    pub fn burn_torch(&mut self, dt: f32, time: f32) -> bool {
        let mut st = lock(&self.shared);
        if !(dt.is_finite() && dt > 0.0 && time > 0.0) {
            return false;
        }
        let burned = st.torch_burned + dt.min(MAX_BURN);
        let spent = burned >= time.min(MAX_BURN);
        st.torch_burned = if spent { 0.0 } else { burned };
        spent
    }

    /// No torch is held, or one is put on anew: it has its whole time.
    pub fn rest_torch(&mut self) {
        lock(&self.shared).torch_burned = 0.0;
    }

    /// Those who hold a torch the game took out for them, with the torch:
    /// `GetEquippedItemType` of the left hand answers 11 for them. Their
    /// inventory and what they wear are left alone.
    pub fn set_torches_out(&mut self, out: &BTreeMap<GlobalFormId, GlobalFormId>) {
        let mut st = lock(&self.shared);
        if st.torches_out != *out {
            st.torches_out = out.clone();
        }
    }

    /// The seconds the torch in hand has burned.
    pub fn torch_burned(&self) -> f32 {
        lock(&self.shared).torch_burned
    }
}
