//! The `CTRL` section: what scripts took from the player and the screen
//! fade ([`sky_runtime::player_controls`]).

use sky_runtime::player_controls::{ControlsState, Fade, MAX_RESTRAINED};

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    let c = &save.runtime.controls;
    w.u8(c.disabled);
    w.u8(c.pov_off);
    w.u8(c.chargen);
    w.u8(u8::from(c.hide_arms));
    w.u8(u8::from(c.hud_cart));
    w.u8(u8::from(c.cart_lost));
    let restrained: Vec<_> = c.restrained.iter().copied().collect();
    w.records(&restrained, |w, id| w.form(*id));
    let fade: Vec<_> = c.fade.into_iter().collect();
    w.records(&fade, |w, f| {
        w.u8(u8::from(f.out));
        w.u8(u8::from(f.white));
        w.f32(f.before);
        w.f32(f.duration);
        w.f32(f.elapsed);
    });
    let seat: Vec<_> = c.seat.into_iter().collect();
    w.records(&seat, |w, s| w.f32(*s));
}

/// Reads `CTRL` into `save` (a save without it has every control). A
/// restrained actor of a plugin that is gone is dropped.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let mut c = ControlsState {
        disabled: r.u8()?,
        pov_off: r.u8()?,
        chargen: r.u8()?,
        hide_arms: r.u8()? != 0,
        hud_cart: r.u8()? != 0,
        cart_lost: r.u8()? != 0,
        ..ControlsState::default()
    };
    let restrained = r.records_some(|r| r.form())?;
    if restrained.len() > MAX_RESTRAINED {
        return Err(Error::Corrupt("too many restrained".into()));
    }
    for id in restrained {
        if !c.restrained.insert(id) {
            return Err(Error::Corrupt("an actor restrained twice".into()));
        }
    }
    let fade = r.records_some(|r| {
        Ok(Some(Fade {
            out: r.u8()? != 0,
            white: r.u8()? != 0,
            before: r.f32()?,
            duration: r.f32()?,
            elapsed: r.f32()?,
        }))
    })?;
    let seat = r.records_some(|r| r.f32().map(Some))?;
    if fade.len() > 1 || seat.len() > 1 {
        return Err(Error::Corrupt("two fades or seats".into()));
    }
    c.fade = fade.first().copied();
    c.seat = seat.first().copied();
    c.check().map_err(Error::Corrupt)?;
    save.runtime.controls = c;
    Ok(())
}
