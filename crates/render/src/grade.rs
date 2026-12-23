//! Colour grading of the finished frame: the cinematic and tint fields of
//! an image space (`IMGS`), applied when the eye is under water (the
//! water type's `INAM`), in a place with one (cell or weather) and of the
//! running image space modifiers.
//!
//! Fields and layout: see `sky_records::imagespace` (xEdit's TES5
//! definition). How the original combines them is not public:
//!
//! * Tint: the CK wiki's "ImageSpace" page (a search excerpt) says that at
//!   full amount the whole picture is shades of the tint's colour, so the
//!   tint is mixed in as the pixel's luminance times that colour.
//! * Contrast: xEdit's Fallout: New Vegas definition of `IMGS` has an
//!   "Avg Lum Value" beside the contrast, a luminance to scale around.
//!   Skyrim's records have no such field; TODO(unverified) that it takes
//!   the frame's own mean, as here (from a grid of texels).
//!
//! The rest of the maths is the usual reading of the names and is
//! TODO(unverified):
//!
//! ```text
//! grey   = dot(colour, (0.2126, 0.7152, 0.0722))
//! colour = mix(grey, colour, saturation)        (0 grey, 1 unchanged)
//! colour = mix(colour, grey * tint colour, tint amount)
//! colour = (colour - pivot) * contrast + pivot  (pivot: the mean's luminance,
//! colour = colour * brightness                   saturated and tinted alike)
//! ```
//!
//! Image space modifiers (`IMAD`) change the grade with
//! [`ColorGrade::changed`], and their fade colour covers the result last
//! (TODO(unverified), like the rest of the maths).
//!
//! [`ColorGrade::apply`] is the CPU twin of `grade.wgsl`, for tests. The
//! HDR (eye adaptation, bloom) and depth of field parts of an image space
//! are not modelled.

use bytemuck::{Pod, Zeroable};
use glam::Vec3;

use crate::lights::ShadingSpace;

/// A frame's colour grade.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorGrade {
    /// 1 leaves the colours, 0 makes them grey.
    pub saturation: f32,
    /// Multiplier on the result.
    pub brightness: f32,
    /// Scale around mid grey.
    pub contrast: f32,
    /// The colour the frame is mixed toward (authored, gamma-encoded).
    pub tint: Vec3,
    /// Share of the tint in the result, 0..1.
    pub tint_amount: f32,
    /// A colour covering the graded picture.
    pub fade: Vec3,
    /// Share of the fade colour, 0..1.
    pub fade_amount: f32,
}

/// What running image space modifiers change on a grade: `[multiplier,
/// addend]` for the cinematic values, a tint over the grade's and a fade
/// over the picture, each a colour with its alpha.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GradeChange {
    pub saturation: [f32; 2],
    pub brightness: [f32; 2],
    pub contrast: [f32; 2],
    pub tint: [f32; 4],
    pub fade: [f32; 4],
}

impl Default for ColorGrade {
    /// The identity: no change.
    fn default() -> Self {
        ColorGrade {
            saturation: 1.0,
            brightness: 1.0,
            contrast: 1.0,
            tint: Vec3::ZERO,
            tint_amount: 0.0,
            fade: Vec3::ZERO,
            fade_amount: 0.0,
        }
    }
}

impl ColorGrade {
    /// Whether the grade leaves every colour as it is (no pass needed).
    pub fn is_identity(&self) -> bool {
        self.saturation == 1.0
            && self.brightness == 1.0
            && self.contrast == 1.0
            && self.tint_amount <= 0.0
            && self.fade_amount <= 0.0
    }

    /// This grade with `change` on it. Values that are not numbers leave
    /// theirs alone, and the rest stay in a range the frame survives.
    pub fn changed(&self, change: &GradeChange) -> ColorGrade {
        let value = |base: f32, [mult, add]: [f32; 2], max: f32| {
            let v = base * mult + add;
            if v.is_finite() {
                v.clamp(0.0, max)
            } else {
                base
            }
        };
        let alpha = |a: f32| {
            if a.is_finite() {
                a.clamp(0.0, 1.0)
            } else {
                0.0
            }
        };
        let colour = |c: [f32; 4]| Vec3::from_array([c[0], c[1], c[2]].map(alpha));
        let (under, over) = (alpha(self.tint_amount), alpha(change.tint[3]));
        let tint_amount = over + under * (1.0 - over);
        let tint = if tint_amount > 0.0 {
            (colour(change.tint) * over + self.tint * under * (1.0 - over)) / tint_amount
        } else {
            self.tint
        };
        ColorGrade {
            saturation: value(self.saturation, change.saturation, 8.0),
            brightness: value(self.brightness, change.brightness, 16.0),
            contrast: value(self.contrast, change.contrast, 16.0),
            tint,
            tint_amount,
            fade: colour(change.fade),
            fade_amount: alpha(change.fade[3]),
        }
    }

    /// The grade of colour `c` (0..1 per channel) in a frame whose mean
    /// colour is `mean`.
    pub fn apply(&self, c: Vec3, mean: Vec3) -> Vec3 {
        let luma = Vec3::new(0.2126, 0.7152, 0.0722);
        let coloured = |c: Vec3| {
            let grey = c.dot(luma);
            let c = Vec3::splat(grey).lerp(c, self.saturation);
            c.lerp(self.tint * grey, self.tint_amount.clamp(0.0, 1.0))
        };
        let pivot = Vec3::splat(coloured(mean).dot(luma));
        let c = ((coloured(c) - pivot) * self.contrast + pivot) * self.brightness;
        c.max(Vec3::ZERO)
            .lerp(self.fade, self.fade_amount.clamp(0.0, 1.0))
    }

    pub(crate) fn uniform(&self, space: ShadingSpace) -> GradeUniform {
        GradeUniform {
            grade: [
                self.saturation.max(0.0),
                self.brightness.max(0.0),
                self.contrast.max(0.0),
                self.tint_amount.clamp(0.0, 1.0),
            ],
            tint: space.color(self.tint).extend(0.0).to_array(),
            fade: space
                .color(self.fade)
                .extend(self.fade_amount.clamp(0.0, 1.0))
                .to_array(),
        }
    }
}

/// Uniform block of the grade pass, mirrored by `Grade` in `grade.wgsl`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub(crate) struct GradeUniform {
    /// Saturation, brightness, contrast, tint amount.
    pub grade: [f32; 4],
    /// rgb tint colour in the shading space.
    pub tint: [f32; 4],
    /// rgb fade colour in the shading space, a its share.
    pub fade: [f32; 4],
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).abs().max_element() < 1e-5
    }

    const MID: Vec3 = Vec3::splat(0.5);

    #[test]
    fn the_default_grade_is_the_identity() {
        let g = ColorGrade::default();
        assert!(g.is_identity());
        let c = Vec3::new(0.2, 0.5, 0.9);
        assert!(close(g.apply(c, MID), c));
    }

    #[test]
    fn zero_saturation_is_grey_and_keeps_the_luminance() {
        let g = ColorGrade {
            saturation: 0.0,
            ..ColorGrade::default()
        };
        let out = g.apply(Vec3::new(1.0, 0.0, 0.0), MID);
        assert!(close(out, Vec3::splat(0.2126)));
        assert!(!g.is_identity());
    }

    /// The CK wiki: at full amount the picture is shades of the colour.
    #[test]
    fn the_tint_mixes_toward_its_colour_at_the_pixels_luminance() {
        let teal = Vec3::new(0.48, 0.53, 0.52);
        let g = ColorGrade {
            tint: teal,
            tint_amount: 0.1,
            ..ColorGrade::default()
        };
        assert!(close(g.apply(Vec3::ZERO, MID), Vec3::ZERO));
        let out = g.apply(Vec3::splat(0.4), MID);
        assert!(close(out, Vec3::splat(0.36) + teal * 0.04));
        let full = ColorGrade {
            tint_amount: 1.0,
            ..g
        };
        assert!(close(full.apply(Vec3::splat(0.3), MID), teal * 0.3));
        // No amount, no tint.
        let none = ColorGrade {
            tint_amount: 0.0,
            ..g
        };
        assert!(none.is_identity());
    }

    #[test]
    fn contrast_scales_around_the_frames_mean_and_brightness_multiplies() {
        let g = ColorGrade {
            contrast: 2.0,
            ..ColorGrade::default()
        };
        let night = Vec3::splat(0.1);
        assert!(close(g.apply(night, night), night));
        assert!(close(g.apply(Vec3::splat(0.2), night), Vec3::splat(0.3)));
        let b = ColorGrade {
            brightness: 0.5,
            ..ColorGrade::default()
        };
        assert!(close(b.apply(Vec3::splat(0.8), MID), Vec3::splat(0.4)));
    }

    #[test]
    fn a_change_scales_adds_tints_and_covers() {
        let change = GradeChange {
            saturation: [0.0, 0.0],
            brightness: [2.0, 0.5],
            contrast: [1.0, 0.0],
            tint: [1.0, 0.0, 0.0, 0.5],
            fade: [0.0, 0.0, 0.0, 0.5],
        };
        let base = ColorGrade {
            tint: Vec3::Z,
            tint_amount: 0.5,
            ..ColorGrade::default()
        };
        let g = base.changed(&change);
        assert_eq!((g.saturation, g.brightness, g.contrast), (0.0, 2.5, 1.0));
        assert_eq!(g.tint_amount, 0.75);
        assert!(close(g.tint, Vec3::new(2.0 / 3.0, 0.0, 1.0 / 3.0)));
        let plain = ColorGrade {
            fade_amount: 0.5,
            ..ColorGrade::default()
        };
        assert!(!plain.is_identity());
        assert!(close(plain.apply(Vec3::ONE, MID), Vec3::splat(0.5)));
        let bad = GradeChange {
            saturation: [f32::NAN, 0.0],
            brightness: [1e30, 1e30],
            contrast: [-1.0, 0.0],
            tint: [f32::INFINITY; 4],
            fade: [f32::NAN; 4],
        };
        let g = ColorGrade::default().changed(&bad);
        assert_eq!((g.saturation, g.brightness, g.contrast), (1.0, 16.0, 0.0));
        assert_eq!((g.tint_amount, g.fade_amount), (0.0, 0.0));
    }

    #[test]
    fn the_uniform_is_a_multiple_of_16_and_carries_the_grade() {
        assert_eq!(size_of::<GradeUniform>() % 16, 0);
        let g = ColorGrade {
            saturation: 0.8,
            tint: Vec3::new(0.1, 0.2, 0.3),
            tint_amount: 0.1,
            ..ColorGrade::default()
        };
        let u = g.uniform(ShadingSpace::Gamma);
        assert_eq!(u.grade, [0.8, 1.0, 1.0, 0.1]);
        assert_eq!(u.tint[..3], [0.1, 0.2, 0.3]);
        // Linear shading converts the tint colour.
        let l = g.uniform(ShadingSpace::Linear);
        assert!(l.tint[0] < u.tint[0]);
    }
}
