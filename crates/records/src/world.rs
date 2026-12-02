//! Typed views for cells and placed references.

use sky_esp::{Record, decode_zstring};

use crate::error::Result;
use crate::field::*;
use crate::items::RecordView;
use crate::strings::LString;

/// Core leading fields of CELL `XCLL`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CellLighting {
    /// Colours are RGBA bytes as stored.
    pub ambient: u32,
    pub directional: u32,
    pub fog_near_color: u32,
    pub fog_near: f32,
    pub fog_far: f32,
    pub directional_rot_xy: i32,
    pub directional_rot_z: i32,
    pub directional_fade: f32,
    pub fog_clip_distance: f32,
    pub fog_power: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellGrid {
    pub x: i32,
    pub y: i32,
    pub flags: u8,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Cell {
    pub form_id: u32,
    pub edid: String,
    pub full: Option<LString>,
    /// DATA flags (1 or 2 bytes on disk).
    pub flags: Option<u16>,
    pub lighting: Option<CellLighting>,
    pub grid: Option<CellGrid>,
    pub unknown: Vec<Unknown>,
}

impl RecordView for Cell {
    const SIGNATURE: [u8; 4] = *b"CELL";
    fn decode(rec: &Record<'_>, loc: bool) -> Result<Self> {
        let mut v = Cell {
            form_id: rec.form_id(),
            ..Default::default()
        };
        v.unknown = walk(rec, b"CELL", |sig, d| {
            match sig {
                b"EDID" => v.edid = decode_zstring(d),
                b"FULL" => v.full = Some(decode_lstring(d, loc)?),
                b"DATA" => {
                    let mut c = Cursor::new(d);
                    v.flags = Some(match d.len() {
                        1 => u16::from(c.u8()?),
                        _ => c.u16()?,
                    });
                }
                b"XCLC" => {
                    let mut c = Cursor::new(d);
                    let (x, y) = (c.i32()?, c.i32()?);
                    // The flags byte is absent in older files.
                    let flags = if c.remaining() > 0 { c.u8()? } else { 0 };
                    v.grid = Some(CellGrid { x, y, flags });
                }
                b"XCLL" => {
                    let mut c = Cursor::new(d);
                    v.lighting = Some(CellLighting {
                        ambient: c.u32()?,
                        directional: c.u32()?,
                        fog_near_color: c.u32()?,
                        fog_near: c.f32()?,
                        fog_far: c.f32()?,
                        directional_rot_xy: c.i32()?,
                        directional_rot_z: c.i32()?,
                        directional_fade: c.f32()?,
                        fog_clip_distance: c.f32()?,
                        fog_power: c.f32()?,
                    });
                }
                _ => return Ok(false),
            }
            Ok(true)
        })?;
        Ok(v)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Placement {
    pub position: [f32; 3],
    pub rotation: [f32; 3],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnableParent {
    pub parent: FormRef,
    pub flags: u8,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DoorTeleport {
    pub destination: FormRef,
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub flags: u32,
}

/// A placed reference (REFR or ACHR); the two share one layout here.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Placed {
    pub form_id: u32,
    pub edid: Option<String>,
    /// Base object (NAME).
    pub base: Option<FormRef>,
    pub placement: Option<Placement>,
    pub scale: Option<f32>,
    pub enable_parent: Option<EnableParent>,
    pub teleport: Option<DoorTeleport>,
    pub unknown: Vec<Unknown>,
}

fn decode_placed(rec: &Record<'_>, sig4: &[u8; 4]) -> Result<Placed> {
    let mut v = Placed {
        form_id: rec.form_id(),
        ..Default::default()
    };
    v.unknown = walk(rec, sig4, |sig, d| {
        match sig {
            b"EDID" => v.edid = Some(decode_zstring(d)),
            b"NAME" => v.base = Some(Cursor::new(d).form()?),
            b"XSCL" => v.scale = Some(Cursor::new(d).f32()?),
            b"DATA" => {
                let mut c = Cursor::new(d);
                v.placement = Some(Placement {
                    position: c.f32x3()?,
                    rotation: c.f32x3()?,
                });
            }
            b"XESP" => {
                let mut c = Cursor::new(d);
                v.enable_parent = Some(EnableParent {
                    parent: c.form()?,
                    flags: c.u8()?,
                });
            }
            b"XTEL" => {
                let mut c = Cursor::new(d);
                v.teleport = Some(DoorTeleport {
                    destination: c.form()?,
                    position: c.f32x3()?,
                    rotation: c.f32x3()?,
                    flags: c.u32()?,
                });
            }
            _ => return Ok(false),
        }
        Ok(true)
    })?;
    Ok(v)
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Refr(pub Placed);

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Achr(pub Placed);

impl RecordView for Refr {
    const SIGNATURE: [u8; 4] = *b"REFR";
    fn decode(rec: &Record<'_>, _: bool) -> Result<Self> {
        decode_placed(rec, b"REFR").map(Refr)
    }
}

impl RecordView for Achr {
    const SIGNATURE: [u8; 4] = *b"ACHR";
    fn decode(rec: &Record<'_>, _: bool) -> Result<Self> {
        decode_placed(rec, b"ACHR").map(Achr)
    }
}
