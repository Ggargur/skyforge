//! The `RIDE` section: actors tied to vehicles ([`sky_runtime::vehicle`]).

use std::collections::HashSet;

use sky_runtime::vehicle::MAX_RIDERS;

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    w.records(&save.runtime.riders, |w, (rider, vehicle)| {
        w.form(*rider);
        w.form(*vehicle);
    });
}

/// Reads `RIDE` into `save`. A rider or vehicle of a plugin that is gone
/// drops the ride.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let all = r.records_some(|r| {
        let (rider, vehicle) = (r.form()?, r.form()?);
        Ok(rider.zip(vehicle))
    })?;
    let mut riders = HashSet::new();
    if all.len() > MAX_RIDERS || !all.iter().all(|(r, v)| r != v && riders.insert(*r)) {
        return Err(Error::Corrupt("riders twice or too many".into()));
    }
    save.runtime.riders = all;
    Ok(())
}
