//! Typed views for exterior data: worldspaces (`WRLD`), landscape (`LAND`)
//! and landscape textures (`LTEX`).
//!
//! Layouts follow the UESP Skyrim mod file format pages. As with every
//! view, all subrecords stay in `subrecords` so the record data re-emits
//! byte for byte.

use std::borrow::Cow;

use sky_esp::Subrecord;

use crate::error::{ErrorKind, Result};
use crate::field::*;
use crate::items::{RecordView, decode_with, view_accessors};
use crate::strings::{LString, StringTable};

/// Vertices per side of a cell's landscape grid.
pub const LAND_GRID: usize = 33;
/// Vertices in a cell's landscape grid (33 × 33).
pub const LAND_POINTS: usize = LAND_GRID * LAND_GRID;
/// Vertices per side of one quadrant (quadrants share their edge rows).
pub const QUAD_GRID: usize = 17;
/// Game units per landscape height step.
pub const HEIGHT_SCALE: f32 = 8.0;

/// `VHGT`: a float anchor plus 33×33 signed deltas, row-major from the
/// south-west corner, and 3 trailing bytes kept in the raw payload.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeightGrid<'a> {
    pub offset: f32,
    /// 1089 deltas; read as `i8`.
    pub deltas: &'a [u8],
}

impl HeightGrid<'_> {
    /// Absolute heights in game units relative to the cell origin, indexed
    /// `row * 33 + col` (row 0 is the south edge, col 0 the west edge).
    ///
    /// The first value of each row accumulates from the first value of the
    /// row to its south (the anchor for row 0); every other value
    /// accumulates from its west neighbour. The result is scaled by 8.
    pub fn heights(&self) -> [f32; LAND_POINTS] {
        let mut out = [0.0f32; LAND_POINTS];
        let mut row_start = self.offset;
        for r in 0..LAND_GRID {
            let mut acc = 0.0;
            for c in 0..LAND_GRID {
                let i = r * LAND_GRID + c;
                let d = f32::from(self.deltas.get(i).map_or(0, |&b| b as i8));
                if c == 0 {
                    row_start += d;
                    acc = row_start;
                } else {
                    acc += d;
                }
                out[i] = acc * HEIGHT_SCALE;
            }
        }
        out
    }
}

/// One `VTXT` entry: opacity of a layer at a point of its quadrant.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayerPoint {
    /// Index into the quadrant's 17×17 grid (`row * 17 + col`).
    pub position: u16,
    /// Two bytes between position and opacity, as stored.
    pub unknown: [u8; 2],
    pub opacity: f32,
}

/// A `BTXT` base texture or an `ATXT` layer with its `VTXT` opacities.
#[derive(Debug, Clone, PartialEq)]
pub enum LandLayer {
    Base {
        /// `LTEX` (null: the engine's default land texture).
        texture: FormRef,
        quadrant: u8,
        unknown: [u8; 3],
    },
    Alpha {
        texture: FormRef,
        quadrant: u8,
        unknown: u8,
        /// Layer number (0 is the first layer over the base).
        layer: u16,
        points: Vec<LayerPoint>,
    },
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Land<'a> {
    pub form_id: u32,
    /// `DATA` flags.
    pub flags: Option<u32>,
    /// `VNML`: 33×33 × (x, y, z) signed bytes, row-major from the south-west.
    pub normals: Option<&'a [u8]>,
    pub heights: Option<HeightGrid<'a>>,
    /// `VCLR`: 33×33 × (r, g, b) bytes.
    pub colors: Option<&'a [u8]>,
    /// `BTXT`/`ATXT`(+`VTXT`) in file order.
    pub layers: Vec<LandLayer>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl Land<'_> {
    /// Normal of vertex `i` (`row * 33 + col`), as stored (unnormalised).
    pub fn normal(&self, i: usize) -> Option<[i8; 3]> {
        let n = self.normals?.get(i * 3..i * 3 + 3)?;
        Some([n[0] as i8, n[1] as i8, n[2] as i8])
    }
    /// Vertex colour of vertex `i`.
    pub fn color(&self, i: usize) -> Option<[u8; 3]> {
        let c = self.colors?.get(i * 3..i * 3 + 3)?;
        Some([c[0], c[1], c[2]])
    }
}

const GRID_BYTES: usize = LAND_POINTS * 3;

impl<'a> RecordView<'a> for Land<'a> {
    const SIGNATURE: [u8; 4] = *b"LAND";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Land, b"LAND", body, v, |sig, d| {
            match sig {
                b"DATA" => v.flags = Some(parse(d, |c| c.u32())?),
                b"VNML" => {
                    check_size(d, &[GRID_BYTES])?;
                    v.normals = Some(d);
                }
                b"VCLR" => {
                    check_size(d, &[GRID_BYTES])?;
                    v.colors = Some(d);
                }
                b"VHGT" => {
                    check_size(d, &[4 + LAND_POINTS + 3])?;
                    let mut c = Cursor::new(d);
                    let offset = c.f32()?;
                    let deltas = c.bytes(LAND_POINTS)?;
                    v.heights = Some(HeightGrid { offset, deltas });
                }
                b"BTXT" => {
                    v.layers.push(parse(d, |c| {
                        Ok(LandLayer::Base {
                            texture: c.form()?,
                            quadrant: c.u8()?,
                            unknown: [c.u8()?, c.u8()?, c.u8()?],
                        })
                    })?);
                }
                b"ATXT" => {
                    v.layers.push(parse(d, |c| {
                        Ok(LandLayer::Alpha {
                            texture: c.form()?,
                            quadrant: c.u8()?,
                            unknown: c.u8()?,
                            layer: c.u16()?,
                            points: Vec::new(),
                        })
                    })?);
                }
                b"VTXT" => {
                    if d.len() % 8 != 0 {
                        return Err(ErrorKind::NotMultiple {
                            unit: 8,
                            actual: d.len(),
                        });
                    }
                    let Some(LandLayer::Alpha { points, .. }) = v.layers.last_mut() else {
                        return Err(ErrorKind::Invalid("VTXT without a preceding ATXT"));
                    };
                    let mut c = Cursor::new(d);
                    while c.remaining() > 0 {
                        points.push(LayerPoint {
                            position: c.u16()?,
                            unknown: [c.u8()?, c.u8()?],
                            opacity: c.f32()?,
                        });
                    }
                }
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Ltex<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    /// `TNAM`: the `TXST` with the diffuse and normal maps.
    pub texture_set: Option<FormRef>,
    /// `MNAM`: material type.
    pub material: Option<FormRef>,
    /// `HNAM`: Havok friction and restitution.
    pub havok: Option<[u8; 2]>,
    /// `SNAM`: texture specular exponent.
    pub specular_exponent: Option<u8>,
    /// `GNAM`: grasses, in order.
    pub grasses: Vec<FormRef>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Ltex<'a> {
    const SIGNATURE: [u8; 4] = *b"LTEX";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Ltex, b"LTEX", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"TNAM" => v.texture_set = Some(parse(d, |c| c.form())?),
                b"MNAM" => v.material = Some(parse(d, |c| c.form())?),
                b"HNAM" => v.havok = Some(parse(d, |c| Ok([c.u8()?, c.u8()?]))?),
                b"SNAM" => v.specular_exponent = Some(parse(d, |c| c.u8())?),
                b"GNAM" => v.grasses.push(parse(d, |c| c.form())?),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// `WRLD` `DATA` flag "Small World" (UESP).
pub const WRLD_SMALL_WORLD: u8 = 0x01;
/// `WRLD` `DATA` flag "Can't Fast Travel" (xEdit).
pub const WRLD_NO_FAST_TRAVEL: u8 = 0x02;
/// `WRLD` `DATA` flag: the worldspace has no landscape.
pub const WRLD_NO_LANDSCAPE: u8 = 0x10;
/// `WRLD` `DATA` flag "No Grass" (UESP): the worldspace grows no grass.
pub const WRLD_NO_GRASS: u8 = 0x80;

/// `WRLD` `MNAM`: the world map (UESP, "Mod File Format/WRLD"). After the
/// usable dimensions (not kept): the map's north-west and south-east
/// cells, the camera's lowest and highest height and its first pitch, in
/// degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldMapData {
    pub north_west: [i16; 2],
    pub south_east: [i16; 2],
    pub heights: [f32; 2],
    pub pitch: f32,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Wrld<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub full: Option<LString<'a>>,
    /// `WNAM`: parent worldspace.
    pub parent: Option<FormRef>,
    /// `PNAM`: which parts are inherited from the parent.
    pub parent_flags: Option<u16>,
    /// `MNAM`, when it holds the camera's values.
    pub map_data: Option<WorldMapData>,
    /// `ONAM`: world map offset data: scale, then x, y and z offsets.
    pub map_offset: Option<[f32; 4]>,
    /// `DATA` flags (`WRLD_NO_LANDSCAPE`, ...).
    pub flags: Option<u8>,
    /// `NAM0`: south-west corner of the object bounds (x, y), game units.
    pub bounds_min: Option<[f32; 2]>,
    /// `NAM9`: north-east corner of the object bounds (x, y), game units.
    pub bounds_max: Option<[f32; 2]>,
    /// `DNAM`: default land height and default water height.
    pub land_data: Option<[f32; 2]>,
    /// `NAM2`: water type.
    pub water: Option<FormRef>,
    /// `CNAM`: climate.
    pub climate: Option<FormRef>,
    /// `NAM3`: LOD water type.
    pub lod_water: Option<FormRef>,
    /// `NAM4`: LOD water height.
    pub lod_water_height: Option<f32>,
    /// `ZNAM`: default music type (`MUSC`).
    pub music: Option<FormRef>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Wrld<'a> {
    const SIGNATURE: [u8; 4] = *b"WRLD";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, loc: bool) -> Result<Self> {
        decode_with!(Wrld, b"WRLD", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"FULL" => v.full = Some(decode_lstring(d, loc, StringTable::Strings)?),
                b"WNAM" => v.parent = Some(parse(d, |c| c.form())?),
                b"ZNAM" => v.music = Some(parse(d, |c| c.form())?),
                b"PNAM" => v.parent_flags = Some(parse(d, |c| c.u16())?),
                b"DATA" => v.flags = Some(parse(d, |c| c.u8())?),
                // Shorter ones carry no camera; the map then has none.
                b"MNAM" if d.len() >= 28 => {
                    v.map_data = Some(parse(d, |c| {
                        c.u32()?;
                        c.u32()?;
                        let mut cells = [0i16; 4];
                        for v in &mut cells {
                            *v = c.u16()? as i16;
                        }
                        Ok(WorldMapData {
                            north_west: [cells[0], cells[1]],
                            south_east: [cells[2], cells[3]],
                            heights: [c.f32()?, c.f32()?],
                            pitch: c.f32()?,
                        })
                    })?)
                }
                b"ONAM" => {
                    v.map_offset = Some(parse(d, |c| Ok([c.f32()?, c.f32()?, c.f32()?, c.f32()?]))?)
                }
                b"NAM0" => v.bounds_min = Some(parse(d, |c| Ok([c.f32()?, c.f32()?]))?),
                b"NAM9" => v.bounds_max = Some(parse(d, |c| Ok([c.f32()?, c.f32()?]))?),
                b"DNAM" => v.land_data = Some(parse(d, |c| Ok([c.f32()?, c.f32()?]))?),
                b"NAM2" => v.water = Some(parse(d, |c| c.form())?),
                b"CNAM" => v.climate = Some(parse(d, |c| c.form())?),
                b"NAM3" => v.lod_water = Some(parse(d, |c| c.form())?),
                b"NAM4" => v.lod_water_height = Some(parse(d, |c| c.f32())?),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}
