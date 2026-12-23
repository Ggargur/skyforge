//! The local map's view: the loaded cells seen from straight above, turned
//! so the cell's north is up. The picture is the renderer's
//! ([`sky_render::MapShot`]), the movie is [`sky_ui::MapMenu`].
//!
//! The narrowest view is `fMapLocalMinFrustumWidth` (4000), an engine
//! default the STEP Mods guide lists
//! (<https://stepmodifications.org/wiki/Guide:Skyrim_INI/MapMenu>).
//!
//! TODO(unverified): that it is the view's width in units; the width it
//! opens at (the loaded part's longer side, no more than
//! `fMapLocalHeight`, 40000);
//! the zoom a wheel notch and the pan speed; that the view does not turn;
//! and that roofs need no cut (their faces point inwards and are not
//! drawn from above).

use glam::{Vec2, Vec3};
use sky_render::FlyCamera;
use sky_ui::MapInput;

const WIDTH: [f32; 2] = [4_000.0, 40_000.0];
const ZOOM_STEP: f32 = 0.1;
/// Views a second the keys pan.
const PAN: f32 = 0.6;
/// How far off the camera stands: far enough that the perspective of a
/// few thousand units of height does not show.
const DISTANCE: f32 = 200_000.0;
/// Everything this far above the player is drawn.
const ABOVE: f32 = 100_000.0;
/// Short of straight down, where the camera has no up.
const TILT: f32 = 0.001;

/// The camera over the local map.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LocalCamera {
    /// The point in the middle of the picture.
    pub focus: Vec2,
    /// What the picture's width spans, in units.
    pub width: f32,
    /// The cell's north, radians clockwise from +Y.
    pub north: f32,
    /// The player's height.
    z: f32,
    /// The loaded part.
    min: Vec2,
    max: Vec2,
}

impl LocalCamera {
    /// Looking at the player in the loaded part `min`..`max`.
    pub fn new((min, max): (Vec2, Vec2), player: Vec3) -> LocalCamera {
        let finite = |v: Vec2, or: Vec2| if v.is_finite() { v } else { or };
        let at = finite(player.truncate(), Vec2::ZERO);
        let (a, b) = (finite(min, at), finite(max, at));
        let size = (a - b).abs();
        let mut camera = LocalCamera {
            focus: at,
            width: size.max_element().clamp(WIDTH[0], WIDTH[1]),
            north: 0.0,
            z: if player.z.is_finite() { player.z } else { 0.0 },
            min: a.min(b),
            max: a.max(b),
        };
        camera.look_at(at);
        camera
    }

    /// Moves to `at`, kept within the loaded part.
    pub fn look_at(&mut self, at: Vec2) {
        if at.is_finite() {
            self.focus = at.clamp(self.min, self.max);
        }
    }

    /// The picture's right and up on the ground.
    fn axes(&self) -> (Vec2, Vec2) {
        let (sin, cos) = self.north.sin_cos();
        (Vec2::new(cos, -sin), Vec2::new(sin, cos))
    }

    /// Degrees clockwise from the cell's north of a `heading` in degrees
    /// clockwise from +Y.
    pub fn turned(&self, heading: f32) -> f32 {
        heading - self.north.to_degrees()
    }

    /// Where `at` is on a picture of `aspect`, in shares from the top left.
    pub fn project(&self, at: Vec3, aspect: f32) -> [f32; 2] {
        let d = at.truncate() - self.focus;
        let (right, up) = self.axes();
        [
            0.5 + d.dot(right) / self.width,
            0.5 - d.dot(up) * aspect / self.width,
        ]
    }

    /// One frame of the player's input over a picture of `aspect`, the
    /// drag in shares of the picture.
    pub fn drive(&mut self, input: &MapInput, aspect: f32, dt: f32) {
        if input.wheel.is_finite() {
            let zoom = (1.0 - ZOOM_STEP).powf(input.wheel.clamp(-32.0, 32.0));
            self.width = (self.width * zoom).clamp(WIDTH[0], WIDTH[1]);
        }
        let (right, up) = self.axes();
        let [x, y] = input.drag;
        let drag = right * -x * self.width + up * y * self.width / aspect;
        let [north, south, west, east] = input.held.map(|h| f32::from(u8::from(h)));
        let keys = right * (east - west) + up * (north - south);
        let step = keys.normalize_or_zero() * PAN * self.width * dt;
        if drag != Vec2::ZERO || step != Vec2::ZERO {
            self.look_at(self.focus + drag + step);
        }
    }

    /// The camera that draws a picture of `aspect`.
    pub fn camera(&self, aspect: f32) -> FlyCamera {
        let pitch = TILT - std::f32::consts::FRAC_PI_2;
        let mut camera = FlyCamera {
            yaw: std::f32::consts::FRAC_PI_2 - self.north,
            pitch,
            fov_y: 2.0 * (self.width / aspect / 2.0 / DISTANCE).atan(),
            near: DISTANCE - ABOVE,
            ..FlyCamera::default()
        };
        camera.position = self.focus.extend(self.z) - camera.forward() * DISTANCE;
        camera
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ASPECT: f32 = 16.0 / 9.0;

    fn camera() -> LocalCamera {
        let loaded = (Vec2::splat(-10_000.0), Vec2::splat(10_000.0));
        LocalCamera::new(loaded, Vec3::new(100.0, 200.0, 50.0))
    }

    /// Where the drawing camera puts `at`.
    fn drawn(c: &LocalCamera, at: Vec3) -> [f32; 2] {
        let clip = c.camera(ASPECT).view_projection(ASPECT) * at.extend(1.0);
        [
            (clip.x / clip.w + 1.0) / 2.0,
            (1.0 - clip.y / clip.w) / 2.0,
        ]
    }

    #[test]
    fn places_on_the_picture_are_where_the_camera_draws_them() {
        for north in [0.0, 1.5 * std::f32::consts::PI, 2.4] {
            let mut c = camera();
            c.north = north;
            for at in [
                Vec3::new(100.0, 200.0, 50.0),
                Vec3::new(3000.0, -1000.0, 300.0),
                Vec3::new(-2500.0, 1500.0, -400.0),
            ] {
                let (a, b) = (c.project(at, ASPECT), drawn(&c, at));
                let off = (a[0] - b[0]).hypot(a[1] - b[1]);
                assert!(off < 0.005, "north {north}: {a:?} drawn {b:?}");
            }
        }
    }

    #[test]
    fn the_cells_north_is_up() {
        let mut c = camera();
        // North is +X: what is east of the middle is above it.
        c.north = std::f32::consts::FRAC_PI_2;
        let at = c.project(c.focus.extend(0.0) + Vec3::X * 1000.0, ASPECT);
        assert!((at[0] - 0.5).abs() < 1e-4 && at[1] < 0.5, "{at:?}");
        // Heading east is then heading north.
        assert!((c.turned(90.0)).abs() < 1e-3);
    }

    #[test]
    fn the_view_keeps_to_the_loaded_part_and_its_widths() {
        let mut c = camera();
        let far = MapInput {
            wheel: 1.0e30,
            drag: [-1.0e30, 1.0e30],
            ..MapInput::default()
        };
        c.drive(&far, ASPECT, 0.0);
        assert_eq!(c.width, WIDTH[0]);
        assert_eq!(c.focus, Vec2::splat(10_000.0));
        let out = MapInput {
            wheel: -100.0,
            drag: [f32::NAN, f32::INFINITY],
            held: [false, true, true, false],
            ..MapInput::default()
        };
        c.drive(&out, ASPECT, f32::NAN);
        assert!(c.width <= WIDTH[1] && c.focus.is_finite(), "{c:?}");
        let lost = LocalCamera::new(
            (Vec2::splat(f32::NAN), Vec2::splat(f32::INFINITY)),
            Vec3::splat(f32::NAN),
        );
        assert!(lost.focus.is_finite() && lost.width == WIDTH[0]);
    }
}
