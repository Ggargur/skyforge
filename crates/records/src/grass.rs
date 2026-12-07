//! Typed view for grass (`GRAS`), the plants an `LTEX` scatters over the
//! landscape (its `GNAM` list).
//!
//! Layout from the public UESP page (`Skyrim Mod:Mod File Format/GRAS`) and
//! xEdit's TES5 definition: `DATA` is 32 bytes, density, min and max slope
//! (degrees), an unused byte, units from water, 2 unused bytes, the units
//! from water type, position, height and colour ranges, wave period, flags
//! and 3 unused bytes.

use std::borrow::Cow;

use sky_esp::Subrecord;

use crate::error::Result;
use crate::field::*;
use crate::items::{RecordView, decode_with, view_accessors};

/// `GRAS` `DATA` flag: lit per vertex.
pub const GRASS_VERTEX_LIGHTING: u8 = 0x01;
/// `GRAS` `DATA` flag: the height range scales all axes, not only Z.
pub const GRASS_UNIFORM_SCALING: u8 = 0x02;
/// `GRAS` `DATA` flag: tilted to follow the ground.
pub const GRASS_FIT_TO_SLOPE: u8 = 0x04;

/// `GRAS` `DATA` (32 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct GrassData {
    /// 0..=100.
    pub density: u8,
    /// Degrees.
    pub min_slope: u8,
    pub max_slope: u8,
    pub unknown3: u8,
    pub units_from_water: u16,
    pub unknown6: u16,
    /// xEdit's "Units From Water Type": above at least, above at most,
    /// below at least, below at most, either at least, either at most,
    /// either at most above, either at most below (0..=7).
    pub water_type: u32,
    pub position_range: f32,
    pub height_range: f32,
    pub color_range: f32,
    pub wave_period: f32,
    pub flags: u8,
    pub unknown29: [u8; 3],
}

impl GrassData {
    pub fn vertex_lighting(&self) -> bool {
        self.flags & GRASS_VERTEX_LIGHTING != 0
    }
    pub fn uniform_scaling(&self) -> bool {
        self.flags & GRASS_UNIFORM_SCALING != 0
    }
    pub fn fit_to_slope(&self) -> bool {
        self.flags & GRASS_FIT_TO_SLOPE != 0
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Gras<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub bounds: Option<Bounds>,
    pub model: Option<Cow<'a, str>>,
    pub data: Option<GrassData>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Gras<'a> {
    const SIGNATURE: [u8; 4] = *b"GRAS";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Gras, b"GRAS", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"OBND" => v.bounds = Some(decode_bounds(d)?),
                b"MODL" => v.model = Some(text(d)),
                b"DATA" => {
                    v.data = Some(parse(d, |c| {
                        Ok(GrassData {
                            density: c.u8()?,
                            min_slope: c.u8()?,
                            max_slope: c.u8()?,
                            unknown3: c.u8()?,
                            units_from_water: c.u16()?,
                            unknown6: c.u16()?,
                            water_type: c.u32()?,
                            position_range: c.f32()?,
                            height_range: c.f32()?,
                            color_range: c.f32()?,
                            wave_period: c.f32()?,
                            flags: c.u8()?,
                            unknown29: [c.u8()?, c.u8()?, c.u8()?],
                        })
                    })?);
                }
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}
