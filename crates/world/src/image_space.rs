//! Image spaces (`IMGS`): the colour grading a place or a water type gives
//! the frame.
//!
//! Which one holds: an interior's is its `CELL` `XCIM` (the CK wiki's
//! "ImageSpace" page, a search excerpt: set per cell); outdoors it is the
//! weather's `WTHR` `IMSP` for the time of day (UESP `WTHR`; the wiki, same
//! excerpt: a worldspace gets one only through its weather). A cell without
//! `XCIM` has none: neither `LGTM` nor the default objects of xEdit's
//! definitions name one (TODO(unverified): what the original shows there).
//!
//! `DefaultImageSpaceInterior` and `DefaultImageSpaceExterior` have no
//! `CNAM` or `TNAM`: their values are in the older `ENAM` layout of xEdit's
//! definitions, which is not decoded, so they grade nothing here. By its
//! name the first is the likeliest one for a cell without `XCIM`
//! (TODO(unverified)).

use sky_esp::Signature;
use sky_loadorder::GlobalFormId;
use sky_records::imagespace::{Cinematic, Tint};
use sky_records::{Imgs, RecordBody, RecordView};

use crate::error::Result;
use crate::index::World;

/// A resolved `IMGS`, reduced to the grade the renderer applies.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageSpace {
    pub id: GlobalFormId,
    pub edid: String,
    /// `CNAM`; the identity grade when the record has none.
    pub cinematic: Cinematic,
    /// `TNAM`; no tint when the record has none.
    pub tint: Tint,
}

/// The values of an image space the frame is graded with, or a blend of
/// several. All finite and in a range the frame survives, whatever a
/// modded record holds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grading {
    pub saturation: f32,
    pub brightness: f32,
    pub contrast: f32,
    /// The tint colour, 0..1 per channel.
    pub tint: [f32; 3],
    /// Share of the tint, 0..1.
    pub tint_amount: f32,
}

impl Default for Grading {
    /// No change.
    fn default() -> Self {
        Grading {
            saturation: 1.0,
            brightness: 1.0,
            contrast: 1.0,
            tint: [0.0; 3],
            tint_amount: 0.0,
        }
    }
}

impl From<&ImageSpace> for Grading {
    /// A value that is not a number is the identity's.
    fn from(i: &ImageSpace) -> Self {
        let finite = |v: f32, identity: f32, max: f32| {
            if v.is_finite() {
                v.clamp(0.0, max)
            } else {
                identity
            }
        };
        Grading {
            saturation: finite(i.cinematic.saturation, 1.0, 8.0),
            brightness: finite(i.cinematic.brightness, 1.0, 16.0),
            contrast: finite(i.cinematic.contrast, 1.0, 16.0),
            tint: i.tint.color.map(|c| finite(c, 0.0, 1.0)),
            tint_amount: finite(i.tint.amount, 0.0, 1.0),
        }
    }
}

impl Grading {
    /// The weighted sum of `parts` (weights summing to 1). A tint colour
    /// counts by its weight times its amount, so one with no amount does
    /// not pull the others' colour toward its own.
    pub fn mix(parts: &[(Grading, f32)]) -> Grading {
        let sum = |f: &dyn Fn(&Grading) -> f32| parts.iter().map(|(g, w)| f(g) * w).sum::<f32>();
        let tint_amount = sum(&|g| g.tint_amount);
        let tint = if tint_amount > 0.0 {
            std::array::from_fn(|i| sum(&|g| g.tint[i] * g.tint_amount) / tint_amount)
        } else {
            [0.0; 3]
        };
        Grading {
            saturation: sum(&|g| g.saturation),
            brightness: sum(&|g| g.brightness),
            contrast: sum(&|g| g.contrast),
            tint,
            tint_amount,
        }
    }
}

impl World<'_> {
    /// The grading of `IMGS` `id`, `None` when it cannot be read.
    pub(crate) fn grading(&self, id: GlobalFormId) -> Option<Grading> {
        self.image_space(id).ok().map(|i| Grading::from(&i))
    }

    /// Decodes the winning `IMGS` of `id`.
    pub fn image_space(&self, id: GlobalFormId) -> Result<ImageSpace> {
        let missing = || crate::error::Error::RecordNotFound(format!("image space {id:?}"));
        let loc = *self.records.get(&id).ok_or_else(missing)?;
        let rec = self.record_at(loc)?;
        if rec.signature() != Signature(*b"IMGS") {
            return Err(missing());
        }
        let body = RecordBody::new(&rec)?;
        let i = Imgs::decode(&body, false)?;
        Ok(ImageSpace {
            id,
            edid: i.edid.to_string(),
            cinematic: i.cinematic.unwrap_or_default(),
            tint: i.tint.unwrap_or_default(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn space(cinematic: [f32; 3], amount: f32, color: [f32; 3]) -> ImageSpace {
        ImageSpace {
            id: GlobalFormId(1),
            edid: "X".into(),
            cinematic: Cinematic {
                saturation: cinematic[0],
                brightness: cinematic[1],
                contrast: cinematic[2],
            },
            tint: Tint { amount, color },
        }
    }

    #[test]
    fn a_hostile_image_space_stays_in_range() {
        let g = Grading::from(&space(
            [f32::NAN, 1e30, -1.0],
            f32::INFINITY,
            [2.0, f32::NAN, -3.0],
        ));
        assert_eq!((g.saturation, g.brightness, g.contrast), (1.0, 16.0, 0.0));
        assert_eq!((g.tint, g.tint_amount), ([1.0, 0.0, 0.0], 0.0));
    }

    #[test]
    fn a_tint_without_amount_does_not_colour_the_mix() {
        let red = Grading::from(&space([2.0, 1.0, 1.0], 0.5, [1.0, 0.0, 0.0]));
        let none = Grading::from(&space([1.0, 1.0, 1.0], 0.0, [1.0, 1.0, 1.0]));
        let m = Grading::mix(&[(red, 0.5), (none, 0.5)]);
        assert_eq!((m.saturation, m.tint_amount), (1.5, 0.25));
        assert_eq!(m.tint, [1.0, 0.0, 0.0]);
        assert_eq!(Grading::mix(&[(none, 1.0)]).tint, [0.0; 3]);
    }
}
