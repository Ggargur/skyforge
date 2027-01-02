//! The `MARK` section: the map markers whose flags play or scripts
//! changed.

use sky_runtime::markers::MarkerSnapshot;

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The `MARK` section: each marker and its `FNAM` bits, then (appended,
/// only when a script turned fast travel off) a byte 1.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    w.records(&save.runtime.markers.entries, |w, &(id, flags)| {
        w.form(id);
        w.u8(flags);
    });
    if save.runtime.markers.travel_off {
        w.u8(1);
    }
}

/// Reads `MARK` into `save` (a save without it changed no marker). One
/// whose plugin is gone is dropped; what [`MarkerSnapshot::check`]
/// refuses (a marker twice, unknown flags, too many) is refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let mut entries = r.records_some(|r| {
        let id = r.form()?;
        let flags = r.u8()?;
        Ok(id.map(|id| (id, flags)))
    })?;
    entries.sort_unstable_by_key(|e| e.0);
    let travel_off = r.remaining() > 0 && r.bool()?;
    let markers = MarkerSnapshot {
        entries,
        travel_off,
    };
    markers.check().map_err(Error::Corrupt)?;
    save.runtime.markers = markers;
    Ok(())
}
