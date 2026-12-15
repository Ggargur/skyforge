//! The `SKY_` section: weather.

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::Result;

/// The `SKY_` section: the sky's weather state.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    let s = &save.runtime;
    let st = &s.weather;
    w.opt_form(st.current);
    w.opt_form(st.outgoing);
    w.f32(st.transition);
    w.bool(st.accelerated);
    w.bool(st.overridden);
    w.f32(st.hours_to_change);
    w.u64(st.rng);
}

/// Reads `SKY_` into `s` (a save without it leaves the default: the place
/// picks a weather). A weather whose plugin is gone reads as none; a
/// transition without both of its weathers is over. Whether the forms are
/// weathers is checked where the records are: `Runtime::restore`.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let s = &mut save.runtime;
    let current = r.opt_form()?;
    let outgoing = r.opt_form()?;
    let transition = r.f32()?;
    let accelerated = r.bool()?;
    let overridden = r.bool()?;
    let hours_to_change = r.f32()?;
    let rng = r.u64()?;
    let fading = current.is_some() && outgoing.is_some() && transition.is_finite();
    s.weather = sky_runtime::WeatherState {
        current,
        outgoing: outgoing.filter(|_| fading),
        transition: if fading {
            transition.clamp(0.0, 1.0)
        } else {
            1.0
        },
        accelerated: accelerated && fading,
        overridden: overridden && current.is_some(),
        hours_to_change: if hours_to_change.is_finite() {
            hours_to_change
        } else {
            0.0
        },
        rng,
    };
    Ok(())
}
