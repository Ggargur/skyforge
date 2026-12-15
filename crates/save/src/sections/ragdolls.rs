//! The `RGDL` section: the corpses' ragdolls.

use sky_loadorder::GlobalFormId;
use sky_physics::{RagdollBodyState, RagdollState};

use super::common::*;
use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// Bodies a ragdoll has at most (the human skeleton has 18).
pub const MAX_RAGDOLL_BODIES: usize = 256;

/// The `RGDL` section: the corpses' ragdolls.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    let s = &save.world;
    w.records(&s.ragdolls, |w, d| {
        w.form(GlobalFormId(d.key));
        w.bool(d.asleep);
        w.list(&d.bodies, |w, b| {
            w.u32(b.node);
            v3(w, b.position);
            quat(w, b.rotation);
            v3(w, b.velocity);
            v3(w, b.spin);
        });
    });
}

/// Reads `RGDL` into `s` (a save without it has corpses fall again from
/// their rest pose).
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let s = &mut save.world;
    let mut ragdolls: Vec<RagdollState> = r.records_some(|r| {
        let key = r.form()?;
        let asleep = r.bool()?;
        let bodies = r.list(|r| {
            Ok(RagdollBodyState {
                node: r.u32()?,
                position: read_v3(r)?,
                rotation: read_quat(r)?,
                velocity: read_v3(r)?,
                spin: read_v3(r)?,
            })
        })?;
        if bodies.len() > MAX_RAGDOLL_BODIES {
            return Err(Error::Corrupt(format!("a ragdoll of {}", bodies.len())));
        }
        Ok(key.map(|k| RagdollState {
            key: k.0,
            bodies,
            asleep,
        }))
    })?;
    ragdolls.sort_by_key(|d| d.key);
    if ragdolls.windows(2).any(|p| p[0].key == p[1].key) {
        return Err(corrupt("a ragdoll saved twice"));
    }
    s.ragdolls = ragdolls;
    Ok(())
}
