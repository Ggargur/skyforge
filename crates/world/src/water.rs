//! Water: which water plane a cell has and the resolved `WATR` it uses.
//!
//! Rules (from the UESP `CELL`/`WRLD` pages, checked against the vanilla
//! masters: every exterior cell carries the has-water flag and an `XCLW`
//! that is either a finite height or `f32::MAX`; 635 vanilla interiors have a
//! finite `XCLW` but no has-water flag, so the flag decides):
//!
//! * the has-water flag (`DATA` bit 1) off: no water;
//! * otherwise the plane is at `XCLW` when that is a real height, else (any
//!   cell with no usable `XCLW`) at the worldspace default height (`DNAM`),
//!   exteriors only;
//! * type: the cell's `XCWT`, else the worldspace `NAM2` (or its parent's
//!   when `PNAM` inherits water), else the `DefaultWater` record
//!   (`0x00000018`).

use sky_esp::Signature;
use sky_loadorder::GlobalFormId;
use sky_records::water::WaterVisual;
use sky_records::world::CELL_HAS_WATER;
use sky_records::{RecordBody, RecordView, Watr, Wrld};

use crate::error::Result;
use crate::exterior::normalize_texture_path;
use crate::index::World;

pub use crate::exterior::PARENT_USE_WATER;

/// FormID of the engine's default water in `Skyrim.esm`.
pub const DEFAULT_WATER_FORM: u32 = 0x0000_0018;

/// XCLW values at or beyond this magnitude mean "no height" (vanilla uses
/// `f32::MAX` in exteriors and `i32::MIN` as a float in interiors; checked in
/// the real-data tally).
const NO_HEIGHT: f32 = 1.0e9;

/// A cell's water plane.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CellWater {
    /// World Z of the plane.
    pub height: f32,
    /// The type to shade it with (`XCWT`, else the worldspace's, else the
    /// default water); `None` only when no `WATR` could be resolved.
    pub water_type: Option<GlobalFormId>,
}

/// Height of the water plane for a cell, or `None` when the cell has no
/// water. `default_height` is the worldspace `DNAM` default (exteriors
/// only; interiors have no fallback).
pub fn water_height(
    flags: Option<u16>,
    xclw: Option<f32>,
    default_height: Option<f32>,
    interior: bool,
) -> Option<f32> {
    if flags? & CELL_HAS_WATER == 0 {
        return None;
    }
    let usable = |h: f32| h.is_finite() && h.abs() < NO_HEIGHT;
    match xclw.filter(|&h| usable(h)) {
        Some(h) => Some(h),
        None if interior => None,
        None => default_height.filter(|&h| usable(h)),
    }
}

/// Normalises a water noise texture path (`Data\\Textures\\Water\\X.dds`
/// as stored) to `textures/water/x.dds`.
pub fn water_texture_path(raw: &str) -> String {
    let p = normalize_texture_path(raw);
    match p.strip_prefix("textures/data/") {
        Some(rest) if rest.starts_with("textures/") => rest.to_owned(),
        _ => p,
    }
}

/// A resolved `WATR`, owned.
#[derive(Debug, Clone, PartialEq)]
pub struct WaterType {
    pub id: GlobalFormId,
    pub edid: String,
    /// `ANAM`.
    pub opacity: u8,
    /// `FNAM`.
    pub flags: u8,
    /// Normalised `textures/...` paths of the three noise layers.
    pub noise_textures: Vec<String>,
    pub visual: WaterVisual,
    /// `INAM`: the image space seen from under the water.
    pub image_space: Option<GlobalFormId>,
    /// `GNAM`: the related waters, resolved: daytime, nighttime and
    /// underwater (see [`Related`]). Null references are `None`.
    pub related: [Option<GlobalFormId>; 3],
}

/// Indices into [`WaterType::related`].
pub struct Related;

impl Related {
    pub const DAYTIME: usize = 0;
    pub const NIGHTTIME: usize = 1;
    pub const UNDERWATER: usize = 2;
}

impl World<'_> {
    /// The default water (`Skyrim.esm` `0x18`) if the load order has it.
    pub fn default_water(&self) -> Option<GlobalFormId> {
        let id = self.order.resolve(0, DEFAULT_WATER_FORM).ok()?;
        self.records.contains_key(&id).then_some(id)
    }

    /// Decodes the winning `WATR` of `id`.
    pub fn water_type(&self, id: GlobalFormId) -> Result<WaterType> {
        let missing = || crate::error::Error::RecordNotFound(format!("water {id:?}"));
        let loc = *self.records.get(&id).ok_or_else(missing)?;
        let rec = self.record_at(loc)?;
        if rec.signature() != Signature(*b"WATR") {
            return Err(missing());
        }
        let body = RecordBody::new(&rec)?;
        let w = Watr::decode(&body, false)?;
        let resolve = |f: sky_records::FormRef| {
            self.order
                .resolve(loc.plugin as usize, f.raw())
                .ok()
                .filter(|g| *g != GlobalFormId::NULL && f.raw() != 0)
        };
        Ok(WaterType {
            id,
            edid: w.edid.to_string(),
            opacity: w.opacity.unwrap_or(255),
            flags: w.flags.unwrap_or(0),
            noise_textures: w
                .noise_textures
                .iter()
                .filter(|t| !t.is_empty())
                .map(|t| water_texture_path(t))
                .collect(),
            visual: w.visual.unwrap_or_default(),
            image_space: w.image_space.and_then(resolve),
            related: w.related.map_or([None; 3], |r| r.map(resolve)),
        })
    }

    /// The water type of `world` (`NAM2`, following the parent when `PNAM`
    /// inherits water).
    pub fn worldspace_water(&self, world: GlobalFormId) -> Option<GlobalFormId> {
        let mut id = world;
        for _ in 0..8 {
            let loc = *self.records.get(&id)?;
            let rec = self.record_at(loc).ok()?;
            let body = RecordBody::new(&rec).ok()?;
            let w = Wrld::decode(&body, false).ok()?;
            let resolve = |f: sky_records::FormRef| {
                self.order
                    .resolve(loc.plugin as usize, f.raw())
                    .ok()
                    .filter(|g| *g != GlobalFormId::NULL)
            };
            let inherit = w.parent_flags.unwrap_or(0) & PARENT_USE_WATER != 0;
            match (w.water.and_then(resolve), w.parent.and_then(resolve)) {
                (Some(t), _) if !inherit => return Some(t),
                (_, Some(p)) if inherit => id = p,
                (t, _) => return t,
            }
        }
        None
    }

    /// Full resolution of a cell's water: height by [`water_height`], type
    /// by `XCWT`, the worldspace, then the default water.
    pub(crate) fn cell_water(
        &self,
        cell: &sky_records::Cell<'_>,
        plugin: usize,
        world: Option<(GlobalFormId, Option<f32>)>,
    ) -> Option<CellWater> {
        let interior = world.is_none();
        let height = water_height(
            cell.flags,
            cell.water_height,
            world.and_then(|w| w.1),
            interior,
        )?;
        let from_cell = cell
            .water_type
            .and_then(|t| self.order.resolve(plugin, t.raw()).ok())
            .filter(|g| *g != GlobalFormId::NULL);
        let water_type = from_cell
            .or_else(|| world.and_then(|w| self.worldspace_water(w.0)))
            .or_else(|| self.default_water());
        Some(CellWater { height, water_type })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn water_texture_paths_drop_the_data_prefix() {
        assert_eq!(
            water_texture_path("Data\\Textures\\Water\\DefaultWater.dds"),
            "textures/water/defaultwater.dds"
        );
        assert_eq!(
            water_texture_path("Water\\RiverFlow.dds"),
            "textures/water/riverflow.dds"
        );
    }

    #[test]
    fn flag_decides_and_default_applies_to_exteriors_only() {
        let on = Some(CELL_HAS_WATER);
        assert_eq!(
            water_height(on, Some(-8.5), Some(-14000.0), false),
            Some(-8.5)
        );
        assert_eq!(
            water_height(on, Some(f32::MAX), Some(-14000.0), false),
            Some(-14000.0)
        );
        assert_eq!(water_height(on, None, Some(100.0), false), Some(100.0));
        assert_eq!(water_height(on, Some(f32::MAX), Some(-14000.0), true), None);
        assert_eq!(water_height(on, Some(12.0), None, true), Some(12.0));
        // The flag disables water even with a finite XCLW.
        assert_eq!(water_height(Some(1), Some(12.0), None, true), None);
        assert_eq!(water_height(Some(0), Some(12.0), Some(0.0), false), None);
        assert_eq!(water_height(None, Some(12.0), None, true), None);
    }
}
