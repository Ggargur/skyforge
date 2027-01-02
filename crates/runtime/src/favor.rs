//! A follower's favours: the state in which the player's crosshair says
//! what it is to do (the host's, `sky_game`).
//!
//! # Model
//!
//! - `SetPlayerTeammate(abCanDoFavor)` says whether a teammate takes
//!   orders; a save keeps who does not (vanilla's animals and quest
//!   companions).
//! - `Actor.SetDoingFavor(abDoingFavor = true)` puts such a teammate,
//!   alive and enabled, in the state, one at a time; the vanilla
//!   follower dialogue's lines call it. `IsDoingFavor` and the condition
//!   `IsInFavorState` answer it.
//! - The host refuses an order on a reference a script barred
//!   (`ObjectReference.SetNoFavorAllowed`).
//! - The state and its order are not saved: a load ends them.
//!   TODO(unverified): whether the original's save keeps them.

use sky_loadorder::GlobalFormId;
use sky_papyrus::{NativeCall, Value};

use crate::Runtime;
use crate::dialogue::{SayFor, SayStage};
use crate::natives::{boolean, lock, this_ref};
use crate::state::State;

/// What a follower in the state was told to do.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FavorOrder {
    /// Go to this place and wait there.
    Go([f32; 3]),
    /// Pick this placed item up.
    PickUp(GlobalFormId),
}

/// The follower awaiting or carrying out an order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Favor {
    pub actor: GlobalFormId,
    pub order: Option<FavorOrder>,
}

impl State {
    pub(crate) fn set_doing_favor(&mut self, actor: GlobalFormId, on: bool) {
        let doing = self.followers.favor.is_some_and(|f| f.actor == actor);
        if !on {
            if doing {
                self.followers.favor = None;
            }
        } else if !doing
            && self.is_teammate(actor)
            && !self.followers.no_favor.contains(&actor)
            && self.is_dead(actor) != Some(true)
            && !self.is_disabled(actor)
        {
            self.followers.favor = Some(Favor { actor, order: None });
        }
    }

    pub(crate) fn is_doing_favor(&self, actor: GlobalFormId) -> bool {
        self.followers.favor.is_some_and(|f| f.actor == actor)
    }
}

impl Runtime {
    /// The follower in the favour state, if any.
    pub fn favor(&self) -> Option<Favor> {
        lock(&self.shared).followers.favor
    }

    /// `Actor.SetDoingFavor`.
    pub fn set_doing_favor(&mut self, actor: GlobalFormId, on: bool) {
        lock(&self.shared).set_doing_favor(actor, on)
    }

    /// Gives the follower awaiting one its order.
    pub fn order_favor(&mut self, order: FavorOrder) {
        if let Some(f) = lock(&self.shared).followers.favor.as_mut() {
            f.order.get_or_insert(order);
        }
    }

    /// The follower says its line of the favour `subtype` (`AGRE`,
    /// `REFU`, `FEXT` of the game's dialogue), if it has one. An answer
    /// to the player: the pause between barks does not hold it back.
    pub fn favor_line(&mut self, actor: GlobalFormId, subtype: [u8; 4]) -> bool {
        let mut st = lock(&self.shared);
        if st.dialogue.with.is_some() || st.dialogue.speaks_a_line(actor) {
            return false;
        }
        let Some((topic, _)) = st.subtype_info(subtype, actor, None) else {
            return false;
        };
        let who = SayFor::Ambient(actor);
        let said = st.queue_say_staged(actor, topic, who, SayStage::default());
        if said.is_some() {
            st.ambient.speaking.insert(actor);
        }
        said.is_some()
    }

    /// `taker` fetches the placed item `r` on the player's order: whose
    /// it was is judged as for the player, whose crime it is. What
    /// [`Runtime::pick_up`] returns.
    pub fn fetch_item(
        &mut self,
        r: GlobalFormId,
        taker: GlobalFormId,
    ) -> Option<crate::items::PickedUp> {
        lock(&self.shared).fetch(r, taker)
    }
}

/// `Actor.SetDoingFavor`.
pub(crate) fn set_doing_favor(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let actor = this_ref(st, c)?;
    let on = boolean(c, 0, true);
    st.set_doing_favor(actor, on);
    Ok(Value::None)
}

/// `Actor.IsDoingFavor`.
pub(crate) fn is_doing_favor(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let actor = this_ref(st, c)?;
    Ok(Value::Bool(st.is_doing_favor(actor)))
}
