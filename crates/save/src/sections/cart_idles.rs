//! The `CIDL` section: the cart idle each rider was last told
//! ([`sky_runtime::vehicle`]), as the graphs that play it are not saved.

use std::collections::HashSet;

use sky_runtime::vehicle::{MAX_CART_IDLE, MAX_RIDERS};

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    w.records(&save.runtime.cart_idles, |w, (rider, event)| {
        w.form(*rider);
        w.str(event);
    });
}

/// Reads `CIDL` into `save`. A rider of a plugin that is gone drops out.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let all = r.records_some(|r| {
        let (rider, event) = (r.form()?, r.string()?);
        Ok(rider.map(|rider| (rider, event)))
    })?;
    let mut riders = HashSet::new();
    let sound = |(r, e): &(_, String)| e.len() <= MAX_CART_IDLE && riders.insert(*r);
    if all.len() > MAX_RIDERS || !all.iter().all(sound) {
        return Err(Error::Corrupt("cart idles twice or too many".into()));
    }
    save.runtime.cart_idles = all;
    Ok(())
}
