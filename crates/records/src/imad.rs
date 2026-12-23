//! Typed view for image space modifiers (`IMAD`): curves over time of the
//! screen effects a script, spell or blow asks for.
//!
//! Layout after xEdit's TES5 definition (`wbDefinitionsTES5.pas`, record
//! `IMAD`) and checked on every `IMAD` of the game's masters
//! (`tests/it/imad_data.rs`). The UESP page
//! `Skyrim_Mod:Mod_File_Format/IMAD` (seen as a web search excerpt only)
//! agrees on the flag, the duration and the key shapes.
//!
//! * `DNAM`: animatable (u32), duration (f32, seconds), then the key counts
//!   and a few constants of the curves, not read here: each curve's own
//!   size says how many keys it has.
//! * A key is a time and a value (two floats); a colour key (`TNAM` tint,
//!   `NAM3` fade) is a time and red, green, blue, alpha (five floats).
//!   Times are a share of the duration, 0 to 1 (eleven records that are not
//!   animatable have later keys, up to 10).
//! * `BNAM` blur radius, `VNAM` double vision strength, `RNAM` `SNAM`
//!   `UNAM` `NAM1` `NAM2` radial blur (strength, ramp up, start, ramp down,
//!   down start), `WNAM` `XNAM` `YNAM` depth of field (strength, distance,
//!   range), `NAM4` motion blur.
//! * `?IAD`, the first byte a number `n`: the multiplier (`n` below 0x40)
//!   and the addend (`n` - 0x40) of one value: 0..0x10 HDR, 0x11
//!   saturation, 0x12 brightness, 0x13 contrast, 0x14 unused.

use std::borrow::Cow;

use sky_esp::Subrecord;

use crate::error::Result;
use crate::field::*;
use crate::items::{RecordView, decode_with, view_accessors};

/// Values the `?IAD` curves change.
pub const VALUES: usize = 0x15;
pub const SATURATION: usize = 0x11;
pub const BRIGHTNESS: usize = 0x12;
pub const CONTRAST: usize = 0x13;

/// Time (0..1) and value.
pub type Key = [f32; 2];
/// Time (0..1), red, green, blue, alpha.
pub type ColorKey = [f32; 5];

/// The multiplier and the addend of one value over time.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MultAdd {
    pub mult: Vec<Key>,
    pub add: Vec<Key>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Imad<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub animatable: bool,
    /// Seconds.
    pub duration: f32,
    pub tint: Vec<ColorKey>,
    pub fade: Vec<ColorKey>,
    pub blur: Vec<Key>,
    pub double_vision: Vec<Key>,
    /// Strength, ramp up, start, ramp down, down start.
    pub radial_blur: [Vec<Key>; 5],
    /// Strength, distance, range.
    pub depth_of_field: [Vec<Key>; 3],
    pub motion_blur: Vec<Key>,
    /// One per value, in the order of the `?IAD` numbers.
    pub values: [MultAdd; VALUES],
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

fn keys<const N: usize>(d: &[u8]) -> Result<Vec<[f32; N]>, crate::error::ErrorKind> {
    parse(d, |c| {
        let mut all = Vec::with_capacity(c.remaining() / (4 * N));
        while c.remaining() > 0 {
            let mut k = [0.0; N];
            for v in &mut k {
                *v = c.f32()?;
            }
            all.push(k);
        }
        Ok(all)
    })
}

impl<'a> RecordView<'a> for Imad<'a> {
    const SIGNATURE: [u8; 4] = *b"IMAD";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _localized: bool) -> Result<Self> {
        decode_with!(Imad, b"IMAD", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"DNAM" => {
                    let mut c = Cursor::new(d);
                    v.animatable = c.u32()? != 0;
                    v.duration = c.f32()?;
                }
                b"TNAM" => v.tint = keys(d)?,
                b"NAM3" => v.fade = keys(d)?,
                b"BNAM" => v.blur = keys(d)?,
                b"VNAM" => v.double_vision = keys(d)?,
                b"RNAM" => v.radial_blur[0] = keys(d)?,
                b"SNAM" => v.radial_blur[1] = keys(d)?,
                b"UNAM" => v.radial_blur[2] = keys(d)?,
                b"NAM1" => v.radial_blur[3] = keys(d)?,
                b"NAM2" => v.radial_blur[4] = keys(d)?,
                b"WNAM" => v.depth_of_field[0] = keys(d)?,
                b"XNAM" => v.depth_of_field[1] = keys(d)?,
                b"YNAM" => v.depth_of_field[2] = keys(d)?,
                b"NAM4" => v.motion_blur = keys(d)?,
                [n, b'I', b'A', b'D'] => {
                    let n = *n as usize;
                    let (i, add) = if n >= 0x40 {
                        (n - 0x40, true)
                    } else {
                        (n, false)
                    };
                    let Some(value) = v.values.get_mut(i) else {
                        return Ok(false);
                    };
                    let curve = if add { &mut value.add } else { &mut value.mult };
                    *curve = keys(d)?;
                }
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_esp::Record;

    fn sub(sig: &[u8; 4], floats: &[f32]) -> Vec<u8> {
        let mut v = sig.to_vec();
        v.extend((floats.len() as u16 * 4).to_le_bytes());
        v.extend(floats.iter().flat_map(|x| x.to_le_bytes()));
        v
    }

    fn body(subs: &[Vec<u8>]) -> RecordBody<'static> {
        let data = subs.concat();
        let mut v = b"IMAD".to_vec();
        v.extend((data.len() as u32).to_le_bytes());
        v.extend([0u8; 16]);
        v.extend(data);
        let bytes: &'static [u8] = Vec::leak(v);
        RecordBody::new(&Record::parse(bytes).unwrap()).unwrap()
    }

    #[test]
    fn the_curves_decode() {
        let b = body(&[
            sub(b"DNAM", &[f32::from_bits(1), 2.5, 0.0]),
            sub(b"TNAM", &[0.0, 1.0, 0.5, 0.25, 0.8]),
            sub(b"BNAM", &[0.0, 3.0, 1.0, 0.0]),
            sub(&[0x11, b'I', b'A', b'D'], &[0.0, 0.5]),
            sub(&[0x51, b'I', b'A', b'D'], &[0.0, 0.1]),
        ]);
        let i = Imad::decode(&b, false).unwrap();
        assert!(i.animatable);
        assert_eq!(i.duration, 2.5);
        assert_eq!(i.tint, [[0.0, 1.0, 0.5, 0.25, 0.8]]);
        assert_eq!(i.blur, [[0.0, 3.0], [1.0, 0.0]]);
        assert_eq!(i.values[SATURATION].mult, [[0.0, 0.5]]);
        assert_eq!(i.values[SATURATION].add, [[0.0, 0.1]]);
        assert!(i.unknown.is_empty());
    }

    #[test]
    fn hostile_sizes_are_errors_and_unknown_numbers_are_kept() {
        assert!(Imad::decode(&body(&[sub(b"TNAM", &[0.0; 4])]), false).is_err());
        assert!(Imad::decode(&body(&[sub(b"BNAM", &[0.0; 3])]), false).is_err());
        assert!(Imad::decode(&body(&[sub(b"DNAM", &[0.0])]), false).is_err());
        let b = body(&[sub(&[0x15, b'I', b'A', b'D'], &[0.0, 1.0])]);
        assert_eq!(Imad::decode(&b, false).unwrap().unknown.len(), 1);
    }
}
