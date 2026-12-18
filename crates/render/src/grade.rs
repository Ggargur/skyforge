//! Colour grading of the finished frame: the cinematic and tint fields of
//! an image space (`IMGS`), applied when the eye is under water (the
//! water type's `INAM`).
//!
//! Fields and layout: see `sky_records::imagespace` (xEdit's TES5
//! definition). How the original combines them is not public; the
//! maths here is the usual reading of the names and is UNVERIFIED
//! (TODO(unverified)):
//!
//! ```text
//! grey   = dot(colour, (0.2126, 0.7152, 0.0722))
//! colour = mix(grey, colour, saturation)        (0 grey, 1 unchanged)
//! colour = mix(colour, tint colour, tint amount)
//! colour = (colour - 0.5) * contrast + 0.5
//! colour = colour * brightness
//! ```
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
    }

    /// The grade of colour `c` (0..1 per channel).
    pub fn apply(&self, c: Vec3) -> Vec3 {
        let grey = c.dot(Vec3::new(0.2126, 0.7152, 0.0722));
        let c = Vec3::splat(grey).lerp(c, self.saturation);
        let c = c.lerp(self.tint, self.tint_amount.clamp(0.0, 1.0));
        ((c - Vec3::splat(0.5)) * self.contrast + Vec3::splat(0.5)) * self.brightness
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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).abs().max_element() < 1e-5
    }

    #[test]
    fn the_default_grade_is_the_identity() {
        let g = ColorGrade::default();
        assert!(g.is_identity());
        let c = Vec3::new(0.2, 0.5, 0.9);
        assert!(close(g.apply(c), c));
    }

    #[test]
    fn zero_saturation_is_grey_and_keeps_the_luminance() {
        let g = ColorGrade {
            saturation: 0.0,
            ..ColorGrade::default()
        };
        let out = g.apply(Vec3::new(1.0, 0.0, 0.0));
        assert!(close(out, Vec3::splat(0.2126)));
        assert!(!g.is_identity());
    }

    #[test]
    fn the_tint_mixes_toward_its_colour_by_its_amount() {
        let teal = Vec3::new(0.48, 0.53, 0.52);
        let g = ColorGrade {
            tint: teal,
            tint_amount: 0.1,
            ..ColorGrade::default()
        };
        let out = g.apply(Vec3::ZERO);
        assert!(close(out, teal * 0.1));
        let full = ColorGrade {
            tint_amount: 1.0,
            ..g
        };
        assert!(close(full.apply(Vec3::splat(0.3)), teal));
        // No amount, no tint.
        let none = ColorGrade {
            tint_amount: 0.0,
            ..g
        };
        assert!(none.is_identity());
    }

    #[test]
    fn contrast_scales_around_mid_grey_and_brightness_multiplies() {
        let g = ColorGrade {
            contrast: 2.0,
            ..ColorGrade::default()
        };
        assert!(close(g.apply(Vec3::splat(0.5)), Vec3::splat(0.5)));
        assert!(close(g.apply(Vec3::splat(0.6)), Vec3::splat(0.7)));
        let b = ColorGrade {
            brightness: 0.5,
            ..ColorGrade::default()
        };
        assert!(close(b.apply(Vec3::splat(0.8)), Vec3::splat(0.4)));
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
