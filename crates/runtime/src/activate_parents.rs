//! Activate parents (`XAPR`, `XAPD`): activating a reference activates
//! the references that name it as their parent, which is how a lever
//! opens its gate.
//!
//! Activating them is part of the parent's default processing: a blocked
//! or locked parent activates none, and `Activate(x, true)` activates them
//! through a block. So say the game's script sources (`Scripts.zip`):
//! `ActivateAgainAfterDelay`, `dunDustmansCairnLever` and
//! `DLC2defaultSlottedItemActivatorScript` block their activation and call
//! `Activate(self, true)` when the gate is to move; `Tripwire` unblocks,
//! activates and blocks again.
//!
//! After the Creation Kit wiki's "Reference" page, Activate Parents tab
//! (<https://ck.uesp.net/wiki/Reference>): activating any parent activates
//! the child, the parent being the activator; a delay is in seconds;
//! "Parent Activate Only" keeps direct activation off, but not scripts.
//! The page also says containers appear unable to be activated through a
//! parent; that is not reproduced here.
//!
//! A child with a delay is activated that many seconds later, on the real
//! clock that stands still in a menu; a parent activated again meanwhile
//! sends it again (TODO(unverified): what the original does, and what
//! becomes of one whose cell unloads meanwhile; here it is activated
//! there). The wait is saved. A parent may stand in another cell than its
//! child.

use sky_loadorder::GlobalFormId;
use sky_records::{RecordView, Refr};
use sky_world::World;

use crate::state::State;

/// The most activations waiting at once; a further one is dropped.
pub const MAX_DELAYED: usize = 1024;

/// An activation a delay holds back.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Delayed {
    pub child: GlobalFormId,
    pub parent: GlobalFormId,
    /// On the real clock.
    pub due: f64,
}

/// Whether only its activate parents (and scripts) activate `id`: it has
/// "Parent Activate Only" and a parent.
pub(crate) fn parent_only(world: &World<'_>, id: GlobalFormId) -> bool {
    world
        .with_record(id, |info, body| {
            let r = Refr::decode(body, false).ok()?.0;
            let only = r.parent_activate_only && !r.activate_parents.is_empty();
            (info.signature.0 == *b"REFR").then_some(only)
        })
        .and_then(Result::ok)
        .flatten()
        .unwrap_or(false)
}

impl State {
    /// Activates `child` with `parent` in `seconds`.
    pub(crate) fn delay_activation(
        &mut self,
        child: GlobalFormId,
        parent: GlobalFormId,
        seconds: f32,
    ) {
        if self.delayed.len() < MAX_DELAYED {
            let due = self.clock_real + f64::from(seconds);
            self.delayed.push(Delayed { child, parent, due });
        }
    }

    /// The activations whose delay is over, the longest overdue first.
    pub(crate) fn due_activations(&mut self) -> Vec<Delayed> {
        let now = self.clock_real;
        let mut due: Vec<Delayed> = Vec::new();
        self.delayed.retain(|d| {
            let over = d.due <= now;
            if over {
                due.push(*d);
            }
            !over
        });
        due.sort_by(|a, b| a.due.total_cmp(&b.due));
        due
    }

    /// The waits as `(child, parent, seconds left)`, for a save.
    pub(crate) fn delayed_snapshot(&self) -> Vec<(GlobalFormId, GlobalFormId, f32)> {
        (self.delayed.iter())
            .map(|d| (d.child, d.parent, (d.due - self.clock_real).max(0.0) as f32))
            .collect()
    }

    /// Replaces the waits by a save's; `clock_real` is the save's by now.
    pub(crate) fn restore_delayed(&mut self, saved: &[(GlobalFormId, GlobalFormId, f32)]) {
        self.delayed.clear();
        for &(child, parent, left) in saved {
            if check_left(left).is_ok() {
                self.delay_activation(child, parent, left);
            }
        }
    }
}

/// Refuses a time left to wait that is none.
pub fn check_left(seconds: f32) -> Result<(), &'static str> {
    (seconds.is_finite() && seconds >= 0.0)
        .then_some(())
        .ok_or("an activation waits a time that is none")
}
