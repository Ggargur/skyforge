//! The `PHYS` section: the simulated bodies something moved.

use sky_loadorder::GlobalFormId;
use sky_physics::BodyState;

use super::common::*;
use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The `PHYS` section: the simulated bodies something moved.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    let s = &save.world;
    w.records(&s.bodies, |w, b| {
        w.form(GlobalFormId(b.key));
        w.u32(b.part);
        v3(w, b.position);
        quat(w, b.rotation);
        v3(w, b.velocity);
        v3(w, b.spin);
        w.bool(b.asleep);
    });
}

/// Reads `PHYS` into `s` (a save without it has moved clutter at rest
/// where the runtime has it).
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let s = &mut save.world;
    let mut bodies: Vec<BodyState> = r.records_some(|r| {
        let key = r.form()?;
        let part = r.u32()?;
        if part > 0x7e {
            return Err(Error::Corrupt(format!("body part {part}")));
        }
        let position = read_v3(r)?;
        let rotation = read_quat(r)?;
        let velocity = read_v3(r)?;
        let spin = read_v3(r)?;
        let asleep = r.bool()?;
        Ok(key.map(|k| BodyState {
            key: k.0,
            part,
            position,
            rotation,
            velocity,
            spin,
            asleep,
        }))
    })?;
    bodies.sort_by_key(|b| (b.key, b.part));
    if bodies
        .windows(2)
        .any(|p| (p[0].key, p[0].part) == (p[1].key, p[1].part))
    {
        return Err(corrupt("a body saved twice"));
    }
    s.bodies = bodies;
    Ok(())
}
