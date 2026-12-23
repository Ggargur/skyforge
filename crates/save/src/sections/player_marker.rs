//! The `PMRK` section: the player's own marker on the world map.

use sky_runtime::PlayerMarker;

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The `PMRK` section: none or one marker, its worldspace and place.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    w.records(save.runtime.player_marker.as_slice(), |w, m| {
        w.form(m.space);
        m.position.iter().for_each(|&v| w.f32(v));
    });
}

/// Reads `PMRK` into `save` (a save without it has no marker). One whose
/// plugin is gone is dropped; two, or what [`PlayerMarker::check`] refuses
/// (a place that is not finite or past any worldspace), are refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let markers = r.records_some(|r| {
        let space = r.form()?;
        let position = [r.f32()?, r.f32()?, r.f32()?];
        Ok(space.map(|space| PlayerMarker { space, position }))
    })?;
    if markers.len() > 1 {
        return Err(Error::Corrupt(format!("{} player markers", markers.len())));
    }
    save.runtime.player_marker = markers.first().copied();
    if let Some(m) = &save.runtime.player_marker {
        m.check().map_err(Error::Corrupt)?;
    }
    Ok(())
}
