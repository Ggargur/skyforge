//! Typed view for image spaces (`IMGS`): the colour grading the frame gets
//! in a place (a water type's under-water view, a spell, a weather).
//!
//! Layout checked against the vanilla masters (every `IMGS` of Skyrim.esm,
//! Update.esm, Dawnguard.esm and Dragonborn.esm has these sizes; see
//! `tests/it/water_data.rs`) and named after xEdit's TES5 definition
//! (`wbDefinitionsTES5.pas`, record `IMGS`):
//!
//! * `HNAM` (36 bytes): HDR, nine floats: eye adapt speed, bloom blur
//!   radius, bloom threshold, bloom scale, receive bloom threshold, white,
//!   sunlight scale, sky scale, eye adapt strength.
//! * `CNAM` (12): cinematic, three floats: saturation, brightness,
//!   contrast. UNVERIFIED: the order of the last two (the under-water
//!   image space has 1 for both, `DLC01UnderLava01` 5 and 2).
//! * `TNAM` (16): tint, four floats: amount, red, green, blue (0..1).
//! * `DNAM` (12 or 16): depth of field, floats: strength, distance, range
//!   and, in the 16-byte form, a blur radius (not used here).

use std::borrow::Cow;

use sky_esp::Subrecord;

use crate::error::Result;
use crate::field::*;
use crate::items::{RecordView, decode_with, view_accessors};

/// `CNAM`: the cinematic grade.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cinematic {
    /// 1 leaves the colours as they are, 0 is grey.
    pub saturation: f32,
    pub brightness: f32,
    pub contrast: f32,
}

impl Default for Cinematic {
    fn default() -> Self {
        Cinematic {
            saturation: 1.0,
            brightness: 1.0,
            contrast: 1.0,
        }
    }
}

/// `TNAM`: a colour the frame is mixed toward.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Tint {
    /// 0..1 share of the tint colour in the frame.
    pub amount: f32,
    pub color: [f32; 3],
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Imgs<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    /// `HNAM` as stored (see the module docs for the order).
    pub hdr: Option<[f32; 9]>,
    pub cinematic: Option<Cinematic>,
    pub tint: Option<Tint>,
    /// `DNAM` as stored (3 or 4 floats).
    pub depth_of_field: Option<Vec<f32>>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Imgs<'a> {
    const SIGNATURE: [u8; 4] = *b"IMGS";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _localized: bool) -> Result<Self> {
        decode_with!(Imgs, b"IMGS", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"HNAM" => {
                    check_size(d, &[36])?;
                    v.hdr = Some(parse(d, |c| {
                        let mut h = [0.0; 9];
                        for x in &mut h {
                            *x = c.f32()?;
                        }
                        Ok(h)
                    })?);
                }
                b"CNAM" => {
                    check_size(d, &[12])?;
                    v.cinematic = Some(parse(d, |c| {
                        Ok(Cinematic {
                            saturation: c.f32()?,
                            brightness: c.f32()?,
                            contrast: c.f32()?,
                        })
                    })?);
                }
                b"TNAM" => {
                    check_size(d, &[16])?;
                    v.tint = Some(parse(d, |c| {
                        Ok(Tint {
                            amount: c.f32()?,
                            color: [c.f32()?, c.f32()?, c.f32()?],
                        })
                    })?);
                }
                b"DNAM" => {
                    check_size(d, &[12, 16])?;
                    v.depth_of_field = Some(parse(d, |c| {
                        let mut f = Vec::with_capacity(4);
                        while c.remaining() >= 4 {
                            f.push(c.f32()?);
                        }
                        Ok(f)
                    })?);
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

    fn sub(sig: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut v = sig.to_vec();
        v.extend((data.len() as u16).to_le_bytes());
        v.extend(data);
        v
    }

    fn floats(f: &[f32]) -> Vec<u8> {
        f.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    fn body(subs: &[Vec<u8>]) -> RecordBody<'static> {
        let data = subs.concat();
        let mut v = b"IMGS".to_vec();
        v.extend((data.len() as u32).to_le_bytes());
        v.extend(0u32.to_le_bytes());
        v.extend(0x946u32.to_le_bytes());
        v.extend([0u8; 8]);
        v.extend(data);
        let bytes: &'static [u8] = Vec::leak(v);
        RecordBody::new(&Record::parse(bytes).unwrap()).unwrap()
    }

    /// The vanilla `UnderwaterImageSpace` (Update.esm 0x946).
    #[test]
    fn the_underwater_image_space_decodes() {
        let b = body(&[
            sub(b"EDID", b"UnderwaterImageSpace\0"),
            sub(
                b"HNAM",
                &floats(&[35.0, 7.0, 0.6, 0.5, 1.0, 0.85, 0.45, 0.2, 7.0]),
            ),
            sub(b"CNAM", &floats(&[0.8, 1.0, 1.0])),
            sub(b"TNAM", &floats(&[0.1, 0.482, 0.533, 0.518])),
            sub(b"DNAM", &floats(&[1.0, -50.0, 500.0, 18.0])),
        ]);
        let i = Imgs::decode(&b, false).unwrap();
        assert_eq!(i.edid, "UnderwaterImageSpace");
        assert_eq!(i.hdr.unwrap()[0], 35.0);
        assert_eq!(i.cinematic.unwrap().saturation, 0.8);
        let t = i.tint.unwrap();
        assert_eq!((t.amount, t.color), (0.1, [0.482, 0.533, 0.518]));
        assert_eq!(
            i.depth_of_field.as_deref(),
            Some(&[1.0, -50.0, 500.0, 18.0][..])
        );
        assert_eq!(i.subrecords_raw(), b.data());
    }

    #[test]
    fn a_wrong_size_is_an_error_not_a_panic() {
        assert!(Imgs::decode(&body(&[sub(b"CNAM", &[0; 8])]), false).is_err());
        assert!(Imgs::decode(&body(&[sub(b"TNAM", &[0; 20])]), false).is_err());
        assert!(Imgs::decode(&body(&[sub(b"HNAM", &[])]), false).is_err());
    }

    #[test]
    fn a_record_without_fields_has_none() {
        let b = body(&[sub(b"EDID", b"X\0")]);
        let i = Imgs::decode(&b, false).unwrap();
        assert!(i.cinematic.is_none() && i.tint.is_none() && i.hdr.is_none());
    }
}
