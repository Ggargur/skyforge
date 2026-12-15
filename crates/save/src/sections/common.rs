//! Helpers more than one section uses.

use glam::{Quat, Vec3};
use sky_loadorder::GlobalFormId;

use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// Both forms, or none when either's plugin is gone.
pub(super) fn both(
    a: Option<GlobalFormId>,
    b: Option<GlobalFormId>,
) -> Option<(GlobalFormId, GlobalFormId)> {
    Some((a?, b?))
}

pub(super) fn corrupt(what: &str) -> Error {
    Error::Corrupt(what.into())
}

pub(super) fn f32_ok(r: &mut Reader<'_>) -> Result<f32> {
    let x = r.f32()?;
    if x.is_finite() {
        Ok(x)
    } else {
        Err(Error::Corrupt(format!("game state number {x}")))
    }
}

pub(super) fn v3(w: &mut Writer<'_>, v: Vec3) {
    w.f32(v.x);
    w.f32(v.y);
    w.f32(v.z);
}

pub(super) fn read_v3(r: &mut Reader<'_>) -> Result<Vec3> {
    Ok(Vec3::new(f32_ok(r)?, f32_ok(r)?, f32_ok(r)?))
}

pub(super) fn quat(w: &mut Writer<'_>, q: Quat) {
    w.f32(q.x);
    w.f32(q.y);
    w.f32(q.z);
    w.f32(q.w);
}

pub(super) fn read_quat(r: &mut Reader<'_>) -> Result<Quat> {
    let q = Quat::from_xyzw(f32_ok(r)?, f32_ok(r)?, f32_ok(r)?, f32_ok(r)?);
    if q.length_squared() < 1e-6 {
        return Err(corrupt("a rotation of length 0"));
    }
    Ok(q.normalize())
}
