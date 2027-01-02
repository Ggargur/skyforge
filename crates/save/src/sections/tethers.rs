//! The `CART` section: carts tied to horses ([`sky_runtime::tether`]).

use std::collections::HashSet;

use sky_runtime::tether::{MAX_TETHERS, Tether, Trail};

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    w.records(&save.runtime.tethers, |w, (cart, t)| {
        w.form(*cart);
        w.form(t.horse);
        w.u8(u8::from(t.held));
        w.u8(u8::from(t.trail.is_some()));
        if let Some(p) = &t.trail {
            for v in [p.hitch, p.front, p.back, p.spin].concat() {
                w.f32(v);
            }
            w.f32(p.carry);
        }
    });
}

/// Reads `CART` into `save`. A cart or horse of a plugin that is gone drops
/// the tie.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let all = r.records_some(|r| {
        let (cart, horse) = (r.form()?, r.form()?);
        let held = r.u8()? != 0;
        let trail = if r.u8()? == 0 {
            None
        } else {
            let mut v = [0.0; 9];
            for x in &mut v {
                *x = r.f32()?;
            }
            Some(Trail {
                hitch: [v[0], v[1]],
                front: [v[2], v[3]],
                back: [v[4], v[5]],
                spin: [v[6], v[7]],
                carry: v[8],
            })
        };
        Ok(match (cart, horse) {
            (Some(cart), Some(horse)) => Some((cart, Tether { horse, held, trail })),
            _ => None,
        })
    })?;
    if all.len() > MAX_TETHERS {
        return Err(Error::Corrupt("too many tied carts".into()));
    }
    let mut carts = HashSet::new();
    for (cart, t) in &all {
        if !carts.insert(*cart) || t.trail.is_some_and(|p| !p.is_sound()) {
            return Err(Error::Corrupt("a cart tied twice or nowhere".into()));
        }
    }
    save.runtime.tethers = all;
    Ok(())
}
