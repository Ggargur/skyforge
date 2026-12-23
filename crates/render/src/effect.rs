//! Effect shading: what a `BSEffectShaderProperty` adds to the plain
//! unlit surface (the falloff by view angle and the greyscale palette),
//! the shader controllers that animate it (texture scrolling, fades),
//! and the billboard nodes that turn their shapes to the camera.
//!
//! Field meanings follow the public niftools `nif.xml`
//! (`BSEffectShaderProperty`, `EffectShaderControlledVariable`,
//! `BillboardMode`, `NiTimeController` flags). How the original weighs
//! the falloff and reads the palette is not documented: the rules below
//! are marked unverified where they are a choice.

use glam::{Mat4, Vec3};
use sky_nif::{
    AnimData, BSEffectShaderProperty, Controller, ControllerKind, Interpolator, KeyGroup, Nif, Ref,
};

use crate::material::Material;

/// `SkyrimShaderPropertyFlags1` bits only effect shaders use.
pub mod effect_flags {
    /// The texture's green channel picks the colour from the greyscale
    /// palette.
    pub const GREYSCALE_TO_PALETTE_COLOR: u32 = 1 << 4;
    /// The texture's alpha picks the alpha from the palette.
    pub const GREYSCALE_TO_PALETTE_ALPHA: u32 = 1 << 5;
    /// The opacity falls off with the view angle.
    pub const USE_FALLOFF: u32 = 1 << 6;
    /// Soft effect: fades out where it meets the geometry behind it, over
    /// the shader's "Soft Falloff Depth" (nif.xml `SkyrimShaderPropertyFlags1`
    /// `Soft_Effect`, bit 30).
    pub const SOFT_EFFECT: u32 = 1 << 30;
}

/// The view-angle falloff of an effect surface: at `|n·v| = start` (a
/// cosine) the opacity is `start_opacity`, at `stop` it is
/// `stop_opacity`, smoothly between and held outside.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Falloff {
    pub start: f32,
    pub stop: f32,
    pub start_opacity: f32,
    pub stop_opacity: f32,
}

impl Falloff {
    pub fn from_effect(e: &BSEffectShaderProperty) -> Falloff {
        Falloff {
            start: e.falloff_start_angle,
            stop: e.falloff_stop_angle,
            start_opacity: e.falloff_start_opacity,
            stop_opacity: e.falloff_stop_opacity,
        }
    }

    /// The opacity factor for a surface whose normal makes `n_dot_v`
    /// with the view. Twin of `falloff` in `shader.wgsl`. Unverified:
    /// the smoothstep between the two angles.
    pub fn opacity(&self, n_dot_v: f32) -> f32 {
        let x = n_dot_v.abs();
        let span = self.stop - self.start;
        let t = if span.abs() < 1e-6 {
            if (x - self.start) * span.signum() >= 0.0 {
                1.0
            } else {
                0.0
            }
        } else {
            ((x - self.start) / span).clamp(0.0, 1.0)
        };
        let s = t * t * (3.0 - 2.0 * t);
        let a = self.start_opacity.max(0.0);
        let b = self.stop_opacity.min(1.0);
        a + (b - a) * s
    }

    pub fn as_array(&self) -> [f32; 4] {
        [self.start, self.stop, self.start_opacity, self.stop_opacity]
    }
}

/// Where a greyscale texel reads the palette: the colour at (its green,
/// the vertex red times the emissive red), the alpha at (its alpha, the
/// vertex alpha). Twin of the lookup in `shader.wgsl`. Unverified: which
/// channels pick the row; these follow what public viewers do.
pub fn palette_uv(texel_g: f32, texel_a: f32, vertex: [f32; 4], emissive_r: f32) -> [[f32; 2]; 2] {
    let c = |x: f32| x.clamp(0.0, 1.0);
    [
        [c(texel_g), c(vertex[0] * emissive_r)],
        [c(texel_a), c(vertex[3])],
    ]
}

/// What a shader controller drives (`EffectShaderControlledVariable`, and
/// `EffectShaderControlledColor` 0, the emissive colour).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShaderChannel {
    EmissiveMultiple,
    FalloffStartAngle,
    FalloffStopAngle,
    FalloffStartOpacity,
    FalloffStopOpacity,
    Alpha,
    UOffset,
    UScale,
    VOffset,
    VScale,
    EmissiveColor,
}

impl ShaderChannel {
    pub fn from_float(v: u32) -> Option<ShaderChannel> {
        use ShaderChannel::*;
        Some(match v {
            0 => EmissiveMultiple,
            1 => FalloffStartAngle,
            2 => FalloffStopAngle,
            3 => FalloffStartOpacity,
            4 => FalloffStopOpacity,
            5 => Alpha,
            6 => UOffset,
            7 => UScale,
            8 => VOffset,
            9 => VScale,
            _ => return None,
        })
    }
}

/// When a controller plays: its `NiTimeController` timing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Timing {
    /// Cycle type (flags bits 1-2): 0 loop, 1 reverse (ping-pong), 2 clamp.
    pub cycle: u16,
    pub frequency: f32,
    pub phase: f32,
    pub start: f32,
    pub stop: f32,
}

impl Timing {
    pub fn of(c: &Controller) -> Timing {
        Timing {
            cycle: (c.base.flags >> 1) & 3,
            frequency: c.base.frequency,
            phase: c.base.phase,
            start: c.base.start_time,
            stop: c.base.stop_time,
        }
    }

    /// The controller's own time at `seconds` since the model appeared.
    pub fn local(&self, seconds: f64) -> f32 {
        let f = if self.frequency.is_finite() {
            self.frequency
        } else {
            1.0
        };
        let span = (self.stop - self.start) as f64;
        let t = seconds * f as f64 + self.phase as f64;
        if span.is_nan() || span <= 0.0 || !t.is_finite() {
            return self.start;
        }
        let local = match self.cycle {
            2 => t.clamp(0.0, span),
            1 => {
                let u = t.rem_euclid(2.0 * span);
                if u > span { 2.0 * span - u } else { u }
            }
            _ => t.rem_euclid(span),
        };
        self.start + local as f32
    }
}

/// The keys a track samples.
#[derive(Debug, Clone, PartialEq)]
pub enum TrackKeys {
    Float(KeyGroup<f32>),
    Color(KeyGroup<[f32; 3]>),
}

/// One animated shader value.
#[derive(Debug, Clone, PartialEq)]
pub struct ShaderTrack {
    pub channel: ShaderChannel,
    pub timing: Timing,
    pub keys: TrackKeys,
}

/// The shader controllers of one shape's effect shader.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ShaderAnim {
    pub tracks: Vec<ShaderTrack>,
}

/// Controller chains longer than this are cut (a cyclic `next` list).
const MAX_CONTROLLERS: usize = 32;

impl ShaderAnim {
    /// The float and colour controllers on the shader property `shader`
    /// that have keys; None when there are none.
    pub fn from_nif(nif: &Nif, shader: Ref) -> Option<ShaderAnim> {
        let e = nif.get_ref::<BSEffectShaderProperty>(shader)?;
        let mut tracks = Vec::new();
        let mut next = e.net.controller;
        for _ in 0..MAX_CONTROLLERS {
            let Some(c) = nif.get_ref::<Controller>(next) else {
                break;
            };
            next = c.base.next;
            let data = |interp: Ref| -> Option<&AnimData> {
                let i = nif.get_ref::<Interpolator>(interp)?;
                let d = match i {
                    Interpolator::Float { data, .. } | Interpolator::Point3 { data, .. } => *data,
                    _ => None,
                };
                nif.get_ref::<AnimData>(d)
            };
            let track = match &c.kind {
                ControllerKind::ShaderFloat { variable } => {
                    let Some(channel) = ShaderChannel::from_float(*variable) else {
                        continue;
                    };
                    match data(c.interpolator) {
                        Some(AnimData::Float(g)) if !g.keys.is_empty() => {
                            Some((channel, TrackKeys::Float(g.clone())))
                        }
                        _ => None,
                    }
                }
                ControllerKind::ShaderColor { color: 0 } => match data(c.interpolator) {
                    Some(AnimData::Pos(g)) if !g.keys.is_empty() => {
                        Some((ShaderChannel::EmissiveColor, TrackKeys::Color(g.clone())))
                    }
                    _ => None,
                },
                _ => None,
            };
            if let Some((channel, keys)) = track {
                tracks.push(ShaderTrack {
                    channel,
                    timing: Timing::of(c),
                    keys,
                });
            }
        }
        (!tracks.is_empty()).then_some(ShaderAnim { tracks })
    }

    /// `base` with every track sampled at `seconds`.
    pub fn apply(&self, base: &Material, seconds: f64) -> Material {
        let mut m = base.clone();
        for t in &self.tracks {
            let at = t.timing.local(seconds);
            match &t.keys {
                TrackKeys::Float(g) => {
                    let Some(v) = g.evaluate(at).filter(|v| v.is_finite()) else {
                        continue;
                    };
                    fn falloff(m: &mut Material) -> &mut Falloff {
                        m.falloff.get_or_insert(Falloff {
                            start: 1.0,
                            stop: 1.0,
                            start_opacity: 1.0,
                            stop_opacity: 1.0,
                        })
                    }
                    match t.channel {
                        ShaderChannel::FalloffStartAngle => falloff(&mut m).start = v,
                        ShaderChannel::FalloffStopAngle => falloff(&mut m).stop = v,
                        ShaderChannel::FalloffStartOpacity => falloff(&mut m).start_opacity = v,
                        ShaderChannel::FalloffStopOpacity => falloff(&mut m).stop_opacity = v,
                        ShaderChannel::EmissiveMultiple => m.emissive_multiple = v,
                        ShaderChannel::Alpha => m.opacity = v,
                        ShaderChannel::UOffset => m.uv_offset[0] = v,
                        ShaderChannel::UScale => m.uv_scale[0] = v,
                        ShaderChannel::VOffset => m.uv_offset[1] = v,
                        ShaderChannel::VScale => m.uv_scale[1] = v,
                        ShaderChannel::EmissiveColor => {}
                    }
                }
                TrackKeys::Color(g) => {
                    if let Some(c) = g.evaluate(at).filter(|c| c.iter().all(|x| x.is_finite())) {
                        m.emissive_color = c;
                    }
                }
            }
        }
        m
    }
}

/// `BillboardMode` of an `NiBillboardNode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Billboard {
    /// Turns to face the camera on every axis (modes 0, 2: always and
    /// rigid face camera; 3, 4: face centre, treated alike).
    FaceCamera,
    /// Turns only about its own long (+Y) axis, its face (+Z) to the
    /// camera: the ribbons of mode 1 (the perk constellation's lines,
    /// vanilla's beams and streaks).
    AboutLongAxis,
    /// Turns only about its own up (+Z) axis, its +Y to the camera: the
    /// Z-up cards of mode 5, which lie flat with their face along +Y
    /// (spell hand and cast art).
    AboutUp,
}

impl Billboard {
    pub fn from_mode(mode: u16) -> Billboard {
        match mode {
            1 => Billboard::AboutLongAxis,
            5 | 9 => Billboard::AboutUp,
            _ => Billboard::FaceCamera,
        }
    }

    /// The node's world transform `node` turned toward the camera at
    /// `eye`, its position and scale kept. `FaceCamera` points its local
    /// +Z at the camera with +Y as close to world up as that allows
    /// (vanilla's glow cards lie in their node's XY plane); `AboutUp`
    /// keeps the node's own +Y (the long axis of the ribbons that use it,
    /// like the perk constellation's lines) and turns its face, local +Z,
    /// to the camera (unverified). Both stay rotations (no mirroring).
    pub fn orient(self, node: Mat4, eye: Vec3) -> Mat4 {
        let (scale, _, at) = node.to_scale_rotation_translation();
        let to_eye = eye - at;
        let r = match self {
            Billboard::FaceCamera => {
                let facing = to_eye.normalize_or(Vec3::Y);
                let mut right = facing.cross(Vec3::Z);
                if right.length_squared() < 1e-8 {
                    right = Vec3::X;
                }
                let right = right.normalize();
                let new_up = right.cross(facing).normalize_or(Vec3::Z);
                // The face (local +Z, the plane of vanilla's glow cards)
                // to the camera, +Y up the screen.
                Mat4::from_cols(
                    (-right).extend(0.0),
                    new_up.extend(0.0),
                    facing.extend(0.0),
                    at.extend(1.0),
                )
            }
            Billboard::AboutUp => {
                let up = node.z_axis.truncate().normalize_or(Vec3::Z);
                let mut facing = to_eye - up * to_eye.dot(up);
                if facing.length_squared() < 1e-8 {
                    // Looking along the axis: any face will do.
                    facing = up.any_orthonormal_vector();
                }
                let facing = facing.normalize();
                // Turning about local +Z, local +Y to the camera.
                let right = facing.cross(up);
                Mat4::from_cols(
                    right.extend(0.0),
                    facing.extend(0.0),
                    up.extend(0.0),
                    at.extend(1.0),
                )
            }
            Billboard::AboutLongAxis => {
                let up = node.y_axis.truncate().normalize_or(Vec3::Y);
                let mut facing = to_eye - up * to_eye.dot(up);
                if facing.length_squared() < 1e-8 {
                    // Looking along the axis: any face will do.
                    facing = up.any_orthonormal_vector();
                }
                let facing = facing.normalize();
                let right = up.cross(facing);
                Mat4::from_cols(
                    right.extend(0.0),
                    up.extend(0.0),
                    facing.extend(0.0),
                    at.extend(1.0),
                )
            }
        };
        r * Mat4::from_scale(scale)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn falloff_goes_from_the_start_opacity_to_the_stop_opacity() {
        let f = Falloff {
            start: 1.0,
            stop: 0.0,
            start_opacity: 1.0,
            stop_opacity: 0.0,
        };
        // Face on: the start angle's opacity; edge on: the stop's.
        assert!((f.opacity(1.0) - 1.0).abs() < 1e-6);
        assert!(f.opacity(0.0).abs() < 1e-6);
        assert!((f.opacity(-1.0) - 1.0).abs() < 1e-6, "both sides alike");
        let mid = f.opacity(0.5);
        assert!((mid - 0.5).abs() < 1e-6, "{mid}");
        // Monotonic between.
        assert!(f.opacity(0.8) > f.opacity(0.3));
        // Held past the ends; opacities clamped to 0..=1.
        let g = Falloff {
            start: 0.8,
            stop: 0.2,
            start_opacity: -1.0,
            stop_opacity: 3.0,
        };
        assert_eq!(g.opacity(1.0), 0.0);
        assert_eq!(g.opacity(0.0), 1.0);
    }

    #[test]
    fn the_palette_is_read_by_green_and_alpha() {
        let [c, a] = palette_uv(0.25, 0.75, [0.5, 1.0, 1.0, 0.4], 1.0);
        assert_eq!(c, [0.25, 0.5]);
        assert_eq!(a, [0.75, 0.4]);
        let [c, _] = palette_uv(2.0, -1.0, [1.0; 4], 3.0);
        assert_eq!(c, [1.0, 1.0], "clamped");
    }

    #[test]
    fn controller_time_loops_reverses_or_clamps() {
        let t = |cycle| Timing {
            cycle,
            frequency: 1.0,
            phase: 0.0,
            start: 0.0,
            stop: 2.0,
        };
        assert!((t(0).local(2.5) - 0.5).abs() < 1e-5);
        assert!((t(1).local(2.5) - 1.5).abs() < 1e-5);
        assert!((t(1).local(4.5) - 0.5).abs() < 1e-5);
        assert_eq!(t(2).local(9.0), 2.0);
        let fast = Timing {
            frequency: 2.0,
            phase: 0.5,
            ..t(0)
        };
        assert!((fast.local(1.0) - 0.5).abs() < 1e-5, "{}", fast.local(1.0));
        let empty = Timing { stop: 0.0, ..t(0) };
        assert_eq!(empty.local(5.0), 0.0);
    }

    #[test]
    fn tracks_scroll_and_fade_the_material() {
        use sky_nif::{Key, KeyType};
        let keys = |pts: &[(f32, f32)]| KeyGroup {
            interpolation: KeyType::Linear,
            keys: pts.iter().map(|&(t, v)| Key::new(t, v)).collect(),
        };
        let timing = Timing {
            cycle: 0,
            frequency: 1.0,
            phase: 0.0,
            start: 0.0,
            stop: 1.0,
        };
        let anim = ShaderAnim {
            tracks: vec![
                ShaderTrack {
                    channel: ShaderChannel::VOffset,
                    timing,
                    keys: TrackKeys::Float(keys(&[(0.0, 0.0), (1.0, 1.0)])),
                },
                ShaderTrack {
                    channel: ShaderChannel::Alpha,
                    timing,
                    keys: TrackKeys::Float(keys(&[(0.0, 1.0), (1.0, 0.0)])),
                },
            ],
        };
        let base = Material::default();
        let m = anim.apply(&base, 0.25);
        assert!((m.uv_offset[1] - 0.25).abs() < 1e-5);
        assert!((m.opacity - 0.75).abs() < 1e-5);
        assert_eq!(m.falloff, None, "no falloff appears from other channels");
        // Looping.
        let m = anim.apply(&base, 3.5);
        assert!((m.uv_offset[1] - 0.5).abs() < 1e-5);
    }

    #[test]
    fn a_billboard_faces_the_camera() {
        let node = Mat4::from_scale_rotation_translation(
            Vec3::splat(2.0),
            glam::Quat::from_rotation_z(1.0),
            Vec3::new(10.0, 0.0, 0.0),
        );
        let eye = Vec3::new(10.0, -100.0, 50.0);
        let m = Billboard::FaceCamera.orient(node, eye);
        let at = m.w_axis.truncate();
        assert!((at - Vec3::new(10.0, 0.0, 0.0)).length() < 1e-4, "kept");
        let facing = m.z_axis.truncate();
        assert!((facing.length() - 2.0).abs() < 1e-4, "scale kept");
        let to_eye = (eye - at).normalize();
        assert!(facing.normalize().dot(to_eye) > 0.999);
        assert!(m.determinant() > 0.0, "not mirrored");
        // About its long axis: keeps it (a ribbon along the node's +Y),
        // turns its face to the camera.
        let dir = Vec3::new(1.0, 2.0, 3.0).normalize();
        let node = Mat4::from_rotation_translation(glam::Quat::from_rotation_arc(Vec3::Y, dir), at);
        let m = Billboard::AboutLongAxis.orient(node, eye);
        assert!(m.y_axis.truncate().dot(dir) > 0.999);
        let face = m.z_axis.truncate().normalize();
        let across = (eye - at) - dir * (eye - at).dot(dir);
        assert!(face.dot(across.normalize()) > 0.999);
        assert!(m.determinant() > 0.0, "not mirrored");
        assert_eq!(Billboard::from_mode(1), Billboard::AboutLongAxis);
        assert_eq!(Billboard::from_mode(5), Billboard::AboutUp);
        assert_eq!(Billboard::from_mode(0), Billboard::FaceCamera);
    }

    /// Mode 5's cards are Z-up and lie flat with their face along +Y: they
    /// keep their +Z up and turn that face to the camera on the sides.
    #[test]
    fn an_up_billboard_keeps_its_z_and_turns_its_y_to_the_camera() {
        let at = Vec3::new(5.0, 6.0, 7.0);
        let eye = at + Vec3::new(-30.0, 40.0, 25.0);
        let node = Mat4::from_scale_rotation_translation(
            Vec3::splat(3.0),
            glam::Quat::from_rotation_x(0.0),
            at,
        );
        let m = Billboard::AboutUp.orient(node, eye);
        assert!((m.w_axis.truncate() - at).length() < 1e-4, "kept");
        assert!(m.z_axis.truncate().normalize().dot(Vec3::Z) > 0.999, "up");
        let flat = Vec3::new(eye.x - at.x, eye.y - at.y, 0.0).normalize();
        assert!(m.y_axis.truncate().normalize().dot(flat) > 0.999, "face");
        assert!((m.y_axis.truncate().length() - 3.0).abs() < 1e-4, "scale");
        assert!(m.determinant() > 0.0, "not mirrored");
        // Straight above: no side to turn to, still a clean rotation.
        let m = Billboard::AboutUp.orient(node, at + Vec3::Z * 50.0);
        assert!(m.determinant() > 0.0 && m.determinant().is_finite());
    }

    /// Mode 1 and mode 5 differ by which of the node's axes is kept.
    #[test]
    fn the_two_about_rules_keep_different_axes() {
        let at = Vec3::ZERO;
        let eye = Vec3::new(0.0, -50.0, 20.0);
        let node = Mat4::from_translation(at);
        let up = Billboard::AboutUp.orient(node, eye);
        let long = Billboard::AboutLongAxis.orient(node, eye);
        assert!(up.z_axis.truncate().dot(Vec3::Z) > 0.999);
        assert!(long.y_axis.truncate().dot(Vec3::Y) > 0.999);
        // The up-axis card's +Y goes to the camera's side; the long-axis
        // ribbon's face (+Z) goes to the part of the camera across its
        // +Y (here, above it).
        assert!(up.y_axis.truncate().dot(Vec3::new(0.0, -1.0, 0.0)) > 0.999);
        assert!(long.z_axis.truncate().dot(Vec3::Z) > 0.999);
    }

    #[test]
    fn a_controller_with_no_stop_time_stays_at_its_start() {
        let t = Timing {
            cycle: 2,
            frequency: 1.0,
            phase: 0.0,
            start: 0.5,
            stop: f32::NAN,
        };
        assert_eq!(t.local(1.0), 0.5);
    }
}
