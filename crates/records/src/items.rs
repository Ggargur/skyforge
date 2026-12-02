//! Typed views for simple and item-like records.
//!
//! Every view keeps subrecords it does not interpret in `unknown`, in file
//! order. Large `DATA`/`DNAM` structs are decoded for their core leading
//! fields; trailing bytes beyond those are not retained.

use sky_esp::{Record, decode_zstring};

use crate::error::Result;
use crate::field::*;
use crate::strings::LString;

/// Common constructor shared by all views.
pub trait RecordView: Sized {
    const SIGNATURE: [u8; 4];
    /// Decodes `rec`. `localized` is the plugin's localized flag: it decides
    /// whether string fields hold ids or inline text.
    fn decode(rec: &Record<'_>, localized: bool) -> Result<Self>;
}

fn zs(d: &[u8]) -> String {
    decode_zstring(d)
}

/// GMST value, typed by the EDID prefix (`f`, `i`, `b`, `s`).
#[derive(Debug, Clone, PartialEq)]
pub enum GmstValue {
    Float(f32),
    Int(i32),
    Bool(bool),
    String(LString),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Gmst {
    pub form_id: u32,
    pub edid: String,
    pub value: Option<GmstValue>,
    pub unknown: Vec<Unknown>,
}

impl RecordView for Gmst {
    const SIGNATURE: [u8; 4] = *b"GMST";
    fn decode(rec: &Record<'_>, localized: bool) -> Result<Self> {
        let mut v = Gmst {
            form_id: rec.form_id(),
            ..Default::default()
        };
        v.unknown = walk(rec, b"GMST", |sig, d| {
            match sig {
                b"EDID" => v.edid = zs(d),
                b"DATA" => {
                    let mut c = Cursor::new(d);
                    v.value = Some(match v.edid.as_bytes().first() {
                        Some(b'f') => GmstValue::Float(c.f32()?),
                        Some(b'b') => GmstValue::Bool(c.u32()? != 0),
                        Some(b's') => GmstValue::String(decode_lstring(d, localized)?),
                        _ => GmstValue::Int(c.i32()?),
                    });
                }
                _ => return Ok(false),
            }
            Ok(true)
        })?;
        Ok(v)
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Glob {
    pub form_id: u32,
    pub edid: String,
    /// `s`, `l` or `f`.
    pub kind: Option<u8>,
    pub value: Option<f32>,
    pub unknown: Vec<Unknown>,
}

impl RecordView for Glob {
    const SIGNATURE: [u8; 4] = *b"GLOB";
    fn decode(rec: &Record<'_>, _: bool) -> Result<Self> {
        let mut v = Glob {
            form_id: rec.form_id(),
            ..Default::default()
        };
        v.unknown = walk(rec, b"GLOB", |sig, d| {
            match sig {
                b"EDID" => v.edid = zs(d),
                b"FNAM" => v.kind = Some(Cursor::new(d).u8()?),
                b"FLTV" => v.value = Some(Cursor::new(d).f32()?),
                _ => return Ok(false),
            }
            Ok(true)
        })?;
        Ok(v)
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Kywd {
    pub form_id: u32,
    pub edid: String,
    /// Debug colour as stored (RGBA bytes).
    pub color: Option<u32>,
    pub unknown: Vec<Unknown>,
}

impl RecordView for Kywd {
    const SIGNATURE: [u8; 4] = *b"KYWD";
    fn decode(rec: &Record<'_>, _: bool) -> Result<Self> {
        let mut v = Kywd {
            form_id: rec.form_id(),
            ..Default::default()
        };
        v.unknown = walk(rec, b"KYWD", |sig, d| {
            match sig {
                b"EDID" => v.edid = zs(d),
                b"CNAM" => v.color = Some(Cursor::new(d).u32()?),
                _ => return Ok(false),
            }
            Ok(true)
        })?;
        Ok(v)
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Txst {
    pub form_id: u32,
    pub edid: String,
    pub bounds: Option<Bounds>,
    /// TX00..TX07 texture paths.
    pub textures: [Option<String>; 8],
    pub flags: Option<u16>,
    pub unknown: Vec<Unknown>,
}

impl RecordView for Txst {
    const SIGNATURE: [u8; 4] = *b"TXST";
    fn decode(rec: &Record<'_>, _: bool) -> Result<Self> {
        let mut v = Txst {
            form_id: rec.form_id(),
            ..Default::default()
        };
        v.unknown = walk(rec, b"TXST", |sig, d| {
            match sig {
                b"EDID" => v.edid = zs(d),
                b"OBND" => v.bounds = Some(decode_bounds(d)?),
                b"DNAM" => v.flags = Some(Cursor::new(d).u16()?),
                [b'T', b'X', b'0', n @ b'0'..=b'7'] => {
                    v.textures[usize::from(n - b'0')] = Some(zs(d));
                }
                _ => return Ok(false),
            }
            Ok(true)
        })?;
        Ok(v)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct WeaponData {
    pub value: u32,
    pub weight: f32,
    pub damage: u16,
}

/// Core leading fields of WEAP `DNAM`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct WeaponStats {
    pub animation_type: u8,
    pub speed: f32,
    pub reach: f32,
    pub flags: u16,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Weap {
    pub form_id: u32,
    pub edid: String,
    pub bounds: Option<Bounds>,
    pub full: Option<LString>,
    pub model: Option<String>,
    pub keywords: Vec<FormRef>,
    pub description: Option<LString>,
    pub data: Option<WeaponData>,
    pub stats: Option<WeaponStats>,
    pub unknown: Vec<Unknown>,
}

impl RecordView for Weap {
    const SIGNATURE: [u8; 4] = *b"WEAP";
    fn decode(rec: &Record<'_>, loc: bool) -> Result<Self> {
        let mut v = Weap {
            form_id: rec.form_id(),
            ..Default::default()
        };
        v.unknown = walk(rec, b"WEAP", |sig, d| {
            match sig {
                b"EDID" => v.edid = zs(d),
                b"OBND" => v.bounds = Some(decode_bounds(d)?),
                b"FULL" => v.full = Some(decode_lstring(d, loc)?),
                b"MODL" => v.model = Some(zs(d)),
                b"DESC" => v.description = Some(decode_lstring(d, loc)?),
                b"KSIZ" => {
                    Cursor::new(d).u32()?;
                }
                b"KWDA" => v.keywords = decode_form_array(d)?,
                b"DATA" => {
                    let mut c = Cursor::new(d);
                    v.data = Some(WeaponData {
                        value: c.u32()?,
                        weight: c.f32()?,
                        damage: c.u16()?,
                    });
                }
                b"DNAM" => {
                    let mut c = Cursor::new(d);
                    let animation_type = c.u8()?;
                    c.skip(3)?;
                    let (speed, reach) = (c.f32()?, c.f32()?);
                    let flags = c.u16()?;
                    v.stats = Some(WeaponStats {
                        animation_type,
                        speed,
                        reach,
                        flags,
                    });
                }
                _ => return Ok(false),
            }
            Ok(true)
        })?;
        Ok(v)
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Armo {
    pub form_id: u32,
    pub edid: String,
    pub bounds: Option<Bounds>,
    pub full: Option<LString>,
    pub keywords: Vec<FormRef>,
    pub description: Option<LString>,
    /// Armor race (RNAM).
    pub race: Option<FormRef>,
    /// BOD2: (biped slot mask, armor type).
    pub body: Option<(u32, u32)>,
    /// DATA: (value, weight).
    pub value: Option<i32>,
    pub weight: Option<f32>,
    /// DNAM armor rating, stored x100.
    pub armor_rating: Option<i32>,
    pub unknown: Vec<Unknown>,
}

impl RecordView for Armo {
    const SIGNATURE: [u8; 4] = *b"ARMO";
    fn decode(rec: &Record<'_>, loc: bool) -> Result<Self> {
        let mut v = Armo {
            form_id: rec.form_id(),
            ..Default::default()
        };
        v.unknown = walk(rec, b"ARMO", |sig, d| {
            match sig {
                b"EDID" => v.edid = zs(d),
                b"OBND" => v.bounds = Some(decode_bounds(d)?),
                b"FULL" => v.full = Some(decode_lstring(d, loc)?),
                b"DESC" => v.description = Some(decode_lstring(d, loc)?),
                b"RNAM" => v.race = Some(Cursor::new(d).form()?),
                b"KSIZ" => {
                    Cursor::new(d).u32()?;
                }
                b"KWDA" => v.keywords = decode_form_array(d)?,
                b"BOD2" => {
                    let mut c = Cursor::new(d);
                    v.body = Some((c.u32()?, c.u32()?));
                }
                b"DATA" => {
                    let mut c = Cursor::new(d);
                    v.value = Some(c.i32()?);
                    v.weight = Some(c.f32()?);
                }
                b"DNAM" => v.armor_rating = Some(Cursor::new(d).i32()?),
                _ => return Ok(false),
            }
            Ok(true)
        })?;
        Ok(v)
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Alch {
    pub form_id: u32,
    pub edid: String,
    pub bounds: Option<Bounds>,
    pub full: Option<LString>,
    pub keywords: Vec<FormRef>,
    pub description: Option<LString>,
    pub weight: Option<f32>,
    /// ENIT: (value, flags).
    pub value: Option<i32>,
    pub flags: Option<u32>,
    pub effects: Vec<Effect>,
    pub unknown: Vec<Unknown>,
}

impl RecordView for Alch {
    const SIGNATURE: [u8; 4] = *b"ALCH";
    fn decode(rec: &Record<'_>, loc: bool) -> Result<Self> {
        let mut v = Alch {
            form_id: rec.form_id(),
            ..Default::default()
        };
        v.unknown = walk(rec, b"ALCH", |sig, d| {
            if decode_effect(&mut v.effects, sig, d)? {
                return Ok(true);
            }
            match sig {
                b"EDID" => v.edid = zs(d),
                b"OBND" => v.bounds = Some(decode_bounds(d)?),
                b"FULL" => v.full = Some(decode_lstring(d, loc)?),
                b"DESC" => v.description = Some(decode_lstring(d, loc)?),
                b"KSIZ" => {
                    Cursor::new(d).u32()?;
                }
                b"KWDA" => v.keywords = decode_form_array(d)?,
                b"DATA" => v.weight = Some(Cursor::new(d).f32()?),
                b"ENIT" => {
                    let mut c = Cursor::new(d);
                    v.value = Some(c.i32()?);
                    v.flags = Some(c.u32()?);
                }
                _ => return Ok(false),
            }
            Ok(true)
        })?;
        Ok(v)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BookData {
    pub flags: u8,
    pub book_type: u8,
    /// Skill or spell FormID taught, raw.
    pub teaches: u32,
    pub value: u32,
    pub weight: f32,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Book {
    pub form_id: u32,
    pub edid: String,
    pub bounds: Option<Bounds>,
    pub full: Option<LString>,
    pub keywords: Vec<FormRef>,
    /// Book text (DESC).
    pub text: Option<LString>,
    pub data: Option<BookData>,
    pub unknown: Vec<Unknown>,
}

impl RecordView for Book {
    const SIGNATURE: [u8; 4] = *b"BOOK";
    fn decode(rec: &Record<'_>, loc: bool) -> Result<Self> {
        let mut v = Book {
            form_id: rec.form_id(),
            ..Default::default()
        };
        v.unknown = walk(rec, b"BOOK", |sig, d| {
            match sig {
                b"EDID" => v.edid = zs(d),
                b"OBND" => v.bounds = Some(decode_bounds(d)?),
                b"FULL" => v.full = Some(decode_lstring(d, loc)?),
                b"DESC" => v.text = Some(decode_lstring(d, loc)?),
                b"KSIZ" => {
                    Cursor::new(d).u32()?;
                }
                b"KWDA" => v.keywords = decode_form_array(d)?,
                b"DATA" => {
                    let mut c = Cursor::new(d);
                    let (flags, book_type) = (c.u8()?, c.u8()?);
                    c.skip(2)?;
                    v.data = Some(BookData {
                        flags,
                        book_type,
                        teaches: c.u32()?,
                        value: c.u32()?,
                        weight: c.f32()?,
                    });
                }
                _ => return Ok(false),
            }
            Ok(true)
        })?;
        Ok(v)
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Misc {
    pub form_id: u32,
    pub edid: String,
    pub bounds: Option<Bounds>,
    pub full: Option<LString>,
    pub keywords: Vec<FormRef>,
    pub value: Option<i32>,
    pub weight: Option<f32>,
    pub unknown: Vec<Unknown>,
}

impl RecordView for Misc {
    const SIGNATURE: [u8; 4] = *b"MISC";
    fn decode(rec: &Record<'_>, loc: bool) -> Result<Self> {
        let mut v = Misc {
            form_id: rec.form_id(),
            ..Default::default()
        };
        v.unknown = walk(rec, b"MISC", |sig, d| {
            match sig {
                b"EDID" => v.edid = zs(d),
                b"OBND" => v.bounds = Some(decode_bounds(d)?),
                b"FULL" => v.full = Some(decode_lstring(d, loc)?),
                b"KSIZ" => {
                    Cursor::new(d).u32()?;
                }
                b"KWDA" => v.keywords = decode_form_array(d)?,
                b"DATA" => {
                    let mut c = Cursor::new(d);
                    v.value = Some(c.i32()?);
                    v.weight = Some(c.f32()?);
                }
                _ => return Ok(false),
            }
            Ok(true)
        })?;
        Ok(v)
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Ingr {
    pub form_id: u32,
    pub edid: String,
    pub bounds: Option<Bounds>,
    pub full: Option<LString>,
    pub keywords: Vec<FormRef>,
    pub value: Option<i32>,
    pub weight: Option<f32>,
    /// ENIT: (base cost, flags).
    pub base_cost: Option<i32>,
    pub flags: Option<u32>,
    pub effects: Vec<Effect>,
    pub unknown: Vec<Unknown>,
}

impl RecordView for Ingr {
    const SIGNATURE: [u8; 4] = *b"INGR";
    fn decode(rec: &Record<'_>, loc: bool) -> Result<Self> {
        let mut v = Ingr {
            form_id: rec.form_id(),
            ..Default::default()
        };
        v.unknown = walk(rec, b"INGR", |sig, d| {
            if decode_effect(&mut v.effects, sig, d)? {
                return Ok(true);
            }
            match sig {
                b"EDID" => v.edid = zs(d),
                b"OBND" => v.bounds = Some(decode_bounds(d)?),
                b"FULL" => v.full = Some(decode_lstring(d, loc)?),
                b"KSIZ" => {
                    Cursor::new(d).u32()?;
                }
                b"KWDA" => v.keywords = decode_form_array(d)?,
                b"DATA" => {
                    let mut c = Cursor::new(d);
                    v.value = Some(c.i32()?);
                    v.weight = Some(c.f32()?);
                }
                b"ENIT" => {
                    let mut c = Cursor::new(d);
                    v.base_cost = Some(c.i32()?);
                    v.flags = Some(c.u32()?);
                }
                _ => return Ok(false),
            }
            Ok(true)
        })?;
        Ok(v)
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Stat {
    pub form_id: u32,
    pub edid: String,
    pub bounds: Option<Bounds>,
    pub model: Option<String>,
    /// DNAM: (max angle, material FormID).
    pub max_angle: Option<f32>,
    pub material: Option<FormRef>,
    pub unknown: Vec<Unknown>,
}

impl RecordView for Stat {
    const SIGNATURE: [u8; 4] = *b"STAT";
    fn decode(rec: &Record<'_>, _: bool) -> Result<Self> {
        let mut v = Stat {
            form_id: rec.form_id(),
            ..Default::default()
        };
        v.unknown = walk(rec, b"STAT", |sig, d| {
            match sig {
                b"EDID" => v.edid = zs(d),
                b"OBND" => v.bounds = Some(decode_bounds(d)?),
                b"MODL" => v.model = Some(zs(d)),
                b"DNAM" => {
                    let mut c = Cursor::new(d);
                    v.max_angle = Some(c.f32()?);
                    v.material = Some(c.form()?);
                }
                _ => return Ok(false),
            }
            Ok(true)
        })?;
        Ok(v)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LightData {
    pub time: i32,
    pub radius: u32,
    /// RGBA bytes as stored.
    pub color: u32,
    pub flags: u32,
    pub falloff_exponent: f32,
    pub fov: f32,
    pub near_clip: f32,
    pub flicker_period: f32,
    pub flicker_intensity: f32,
    pub flicker_movement: f32,
    pub value: u32,
    pub weight: f32,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Ligh {
    pub form_id: u32,
    pub edid: String,
    pub bounds: Option<Bounds>,
    pub model: Option<String>,
    pub full: Option<LString>,
    pub fade: Option<f32>,
    pub data: Option<LightData>,
    pub unknown: Vec<Unknown>,
}

impl RecordView for Ligh {
    const SIGNATURE: [u8; 4] = *b"LIGH";
    fn decode(rec: &Record<'_>, loc: bool) -> Result<Self> {
        let mut v = Ligh {
            form_id: rec.form_id(),
            ..Default::default()
        };
        v.unknown = walk(rec, b"LIGH", |sig, d| {
            match sig {
                b"EDID" => v.edid = zs(d),
                b"OBND" => v.bounds = Some(decode_bounds(d)?),
                b"MODL" => v.model = Some(zs(d)),
                b"FULL" => v.full = Some(decode_lstring(d, loc)?),
                b"FNAM" => v.fade = Some(Cursor::new(d).f32()?),
                b"DATA" => {
                    let mut c = Cursor::new(d);
                    v.data = Some(LightData {
                        time: c.i32()?,
                        radius: c.u32()?,
                        color: c.u32()?,
                        flags: c.u32()?,
                        falloff_exponent: c.f32()?,
                        fov: c.f32()?,
                        near_clip: c.f32()?,
                        flicker_period: c.f32()?,
                        flicker_intensity: c.f32()?,
                        flicker_movement: c.f32()?,
                        value: c.u32()?,
                        weight: c.f32()?,
                    });
                }
                _ => return Ok(false),
            }
            Ok(true)
        })?;
        Ok(v)
    }
}
