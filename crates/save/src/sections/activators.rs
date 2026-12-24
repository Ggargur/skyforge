//! The `ACTV` section: activations a delay holds back, and what state
//! objects that move by a graph were left in.

use sky_runtime::object_state::{self, MAX_OBJECT_STATES};
use sky_runtime::{MAX_DELAYED, check_left};

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    let delayed = &save.runtime.delayed_activations;
    w.records(delayed, |w, &(child, parent, left)| {
        w.form(child);
        w.form(parent);
        w.f32(left);
    });
    w.records(&save.runtime.object_states, |w, (id, states)| {
        w.form(*id);
        w.records(states, |w, &(machine, state)| {
            w.u64(machine);
            w.i32(state);
        });
    });
}

/// Reads `ACTV` into `save` (a save without it has nothing waiting and
/// every object as its project starts). What a plugin that is gone placed
/// is dropped; a time that is none, an object listed twice, states no
/// graph is in and more than the game keeps are refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let delayed = r.records_some(|r| {
        let (child, parent, left) = (r.form()?, r.form()?, r.f32()?);
        check_left(left).map_err(|e| Error::Corrupt(e.into()))?;
        Ok(child.zip(parent).map(|(c, p)| (c, p, left)))
    })?;
    let mut states = r.records_some(|r| {
        let id = r.form()?;
        let states = r.records(|r| Ok((r.u64()?, r.i32()?)))?;
        object_state::check(&states).map_err(|e| Error::Corrupt(e.into()))?;
        Ok(id.map(|id| (id, states)))
    })?;
    states.sort_by_key(|s| s.0);
    let twice = states.windows(2).any(|w| w[0].0 == w[1].0);
    if twice || delayed.len() > MAX_DELAYED || states.len() > MAX_OBJECT_STATES {
        return Err(Error::Corrupt("activators no game keeps".into()));
    }
    save.runtime.delayed_activations = delayed;
    save.runtime.object_states = states;
    Ok(())
}
