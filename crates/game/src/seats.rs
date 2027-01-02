//! Who sits on what, to tell of it once ([`Runtime::actor_sat`],
//! [`Runtime::actor_got_up`]): the AI says each tick what pose its actors
//! hold, scripts hear of each change.
//!
//! An actor that leaves the AI (its cell unloads) has not got up: what it
//! was on is kept, and coming back to it tells nothing. A save's memory of
//! one on furniture is taken the same way ([`Seats::loaded`]), so a load
//! does not sit anyone down.
//! TODO(unverified): what the original sends an actor whose cell reloads.
//!
//! [`Runtime::actor_sat`]: sky_runtime::Runtime::actor_sat
//! [`Runtime::actor_got_up`]: sky_runtime::Runtime::actor_got_up

use std::collections::HashMap;

use sky_ai::ActorMemory;
use sky_ai::furniture::MarkerUse;
use sky_ai::procedure::Phase;
use sky_loadorder::GlobalFormId;

/// What a report means: the furniture got up from, and the one sat on.
pub type Change = (Option<GlobalFormId>, Option<GlobalFormId>);

#[derive(Debug, Default)]
pub struct Seats {
    /// What each actor is on, and whether it has been seen on it since it
    /// last came into the AI.
    on: HashMap<GlobalFormId, (GlobalFormId, bool)>,
}

impl Seats {
    /// `actor`, which the AI runs, holds a pose on `furniture`, or none.
    pub fn report(&mut self, actor: GlobalFormId, furniture: Option<GlobalFormId>) -> Change {
        let was = self.on.get(&actor).copied();
        match (was, furniture) {
            (Some((old, _)), Some(new)) if old == new => {
                self.on.insert(actor, (new, true));
                (None, None)
            }
            (was, Some(new)) => {
                self.on.insert(actor, (new, true));
                (was.map(|w| w.0), Some(new))
            }
            // Not yet back on it, after a load or its cell's.
            (Some((old, true)), None) => {
                self.on.remove(&actor);
                (Some(old), None)
            }
            _ => (None, None),
        }
    }

    /// `actor` has left the AI.
    pub fn gone(&mut self, actor: GlobalFormId) {
        if let Some(s) = self.on.get_mut(&actor) {
            s.1 = false;
        }
    }

    /// A save with these memories is loaded: who it has on furniture
    /// sat down before it was made. An idle marker is none.
    pub fn loaded(&mut self, memories: &[ActorMemory]) {
        self.on.clear();
        for m in memories {
            if let Phase::Using { seat, kind, .. } = m.procedure.phase
                && kind != MarkerUse::Stand
            {
                self.on.insert(m.reference, (seat.furniture, false));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_ai::furniture::Seat;
    use sky_ai::package::ProcedureKind;
    use sky_ai::procedure::Procedure;

    /// What a save holds of one on `furniture`.
    fn memory(furniture: GlobalFormId, kind: MarkerUse) -> ActorMemory {
        let mut procedure = Procedure::new(ProcedureKind::Activate);
        procedure.phase = Phase::Using {
            seat: Seat {
                furniture,
                marker: 0,
            },
            kind,
            left: None,
        };
        ActorMemory {
            reference: ME,
            package: GlobalFormId(9),
            seed: 0,
            procedure,
            yaw: 0.0,
            rng: 1,
            evaluate_in: 0.0,
            side: None,
            unseated: false,
            told: false,
            branch: None,
        }
    }

    const ME: GlobalFormId = GlobalFormId(1);
    const CHAIR: GlobalFormId = GlobalFormId(2);
    const BED: GlobalFormId = GlobalFormId(3);

    #[test]
    fn each_change_is_told_once() {
        let mut s = Seats::default();
        assert_eq!(s.report(ME, None), (None, None));
        assert_eq!(s.report(ME, Some(CHAIR)), (None, Some(CHAIR)));
        assert_eq!(s.report(ME, Some(CHAIR)), (None, None));
        assert_eq!(s.report(ME, Some(BED)), (Some(CHAIR), Some(BED)));
        assert_eq!(s.report(ME, None), (Some(BED), None));
        assert_eq!(s.report(ME, None), (None, None));
    }

    #[test]
    fn a_load_and_a_cell_coming_back_sit_nobody_down() {
        let mut s = Seats::default();
        s.loaded(&[memory(CHAIR, MarkerUse::Sit)]);
        assert_eq!(s.report(ME, None), (None, None), "not yet on it");
        assert_eq!(s.report(ME, Some(CHAIR)), (None, None));
        s.gone(ME);
        assert_eq!(s.report(ME, None), (None, None));
        assert_eq!(s.report(ME, Some(CHAIR)), (None, None));
        assert_eq!(s.report(ME, None), (Some(CHAIR), None));
        s.loaded(&[memory(CHAIR, MarkerUse::Sit)]);
        s.loaded(&[]);
        assert_eq!(s.report(ME, Some(CHAIR)), (None, Some(CHAIR)));
    }

    #[test]
    fn one_saved_on_an_idle_marker_has_no_furniture_to_get_up_from() {
        let mut s = Seats::default();
        s.loaded(&[memory(BED, MarkerUse::Stand)]);
        assert_eq!(s.report(ME, None), (None, None));
        assert_eq!(s.report(ME, Some(CHAIR)), (None, Some(CHAIR)));
    }
}
