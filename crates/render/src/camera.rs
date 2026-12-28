//! Z-up fly camera with a reverse-Z infinite projection.

use glam::{Mat4, Vec3};

use crate::mesh::Aabb;

/// Which movement keys are held.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MoveInput {
    pub forward: bool,
    pub back: bool,
    pub left: bool,
    pub right: bool,
    pub up: bool,
    pub down: bool,
    pub fast: bool,
}

/// Free-flying camera. Skyrim space is right-handed with +Z up; one unit
/// is roughly 1.43 cm.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlyCamera {
    pub position: Vec3,
    /// Radians around +Z, 0 looks along +X.
    pub yaw: f32,
    /// Radians above the horizon.
    pub pitch: f32,
    /// Radians turned about the line of sight, clockwise as seen: a head
    /// on its side.
    pub roll: f32,
    /// Units per second.
    pub speed: f32,
    pub fov_y: f32,
    pub near: f32,
}

impl Default for FlyCamera {
    fn default() -> Self {
        FlyCamera {
            position: Vec3::ZERO,
            yaw: 0.0,
            pitch: 0.0,
            roll: 0.0,
            speed: 400.0,
            fov_y: 65f32.to_radians(),
            near: 1.0,
        }
    }
}

/// A projection for what is held close before the eye
/// ([`crate::Scene::set_moving_close_up`]): as large as it is `focus` units
/// ahead, with the perspective of an eye `from` units from there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CloseUp {
    pub focus: f32,
    pub from: f32,
}

impl CloseUp {
    /// The camera that sees it: `camera` drawn back along its view and
    /// narrowed to match. `camera` itself for distances that make no sense.
    pub fn camera(self, camera: &FlyCamera) -> FlyCamera {
        let CloseUp { focus, from } = self;
        if !(focus > 0.0 && from >= focus && from.is_finite()) {
            return *camera;
        }
        FlyCamera {
            position: camera.position - camera.forward() * (from - focus),
            fov_y: 2.0 * ((camera.fov_y * 0.5).tan() * (focus / from)).atan(),
            ..*camera
        }
    }
}

const PITCH_LIMIT: f32 = 1.55;

impl FlyCamera {
    /// How far up or down the camera looks, in radians.
    pub const PITCH_LIMIT: f32 = PITCH_LIMIT;
}

impl FlyCamera {
    pub fn forward(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        Vec3::new(cp * cy, cp * sy, sp)
    }

    pub fn right(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        Vec3::new(sy, -cy, 0.0)
    }

    /// The picture's up: world up, turned by the roll.
    pub fn up(&self) -> Vec3 {
        let right = self.right();
        let level = right.cross(self.forward());
        let (s, c) = self.roll.sin_cos();
        level * c + right * s
    }

    pub fn view(&self) -> Mat4 {
        let up = if self.roll == 0.0 { Vec3::Z } else { self.up() };
        glam::camera::rh::view::look_to_mat4(self.position, self.forward(), up)
    }

    /// Looks along `forward` with `up` as the picture's up, as far as the
    /// pitch goes. Nothing for a `forward` of no direction.
    pub fn aim(&mut self, forward: Vec3, up: Vec3) {
        let Some(f) = forward.try_normalize() else {
            return;
        };
        self.yaw = f.y.atan2(f.x);
        self.pitch = f.z.clamp(-1.0, 1.0).asin().clamp(-PITCH_LIMIT, PITCH_LIMIT);
        let right = self.right();
        let roll = up.dot(right).atan2(up.dot(right.cross(self.forward())));
        self.roll = if roll.is_finite() { roll } else { 0.0 };
    }

    /// Reverse-Z (near → 1, infinity → 0): clear depth to 0, test `Greater`.
    pub fn projection(&self, aspect: f32) -> Mat4 {
        glam::camera::rh::proj::directx::perspective_infinite_reverse(
            self.fov_y,
            aspect.max(1e-3),
            self.near,
        )
    }

    pub fn view_projection(&self, aspect: f32) -> Mat4 {
        self.projection(aspect) * self.view()
    }

    /// Mouse look: `dx`/`dy` in pixels, `sensitivity` radians per pixel.
    pub fn rotate(&mut self, dx: f32, dy: f32, sensitivity: f32) {
        self.yaw -= dx * sensitivity;
        self.pitch = (self.pitch - dy * sensitivity).clamp(-PITCH_LIMIT, PITCH_LIMIT);
    }

    /// Moves for `dt` seconds; `fast` multiplies the speed by 5.
    pub fn update(&mut self, input: &MoveInput, dt: f32) {
        let axis = |pos: bool, neg: bool| f32::from(u8::from(pos)) - f32::from(u8::from(neg));
        let dir = self.forward() * axis(input.forward, input.back)
            + self.right() * axis(input.right, input.left)
            + Vec3::Z * axis(input.up, input.down);
        let speed = if input.fast {
            self.speed * 5.0
        } else {
            self.speed
        };
        self.position += dir.normalize_or_zero() * speed * dt;
    }

    /// Looks at `bounds` from the front-left, far enough to see all of it.
    pub fn frame(&mut self, bounds: &Aabb) {
        let c = bounds.center();
        let r = bounds.radius().max(1.0);
        let dist = r / (self.fov_y * 0.5).sin() * 1.1;
        self.yaw = 45f32.to_radians();
        self.pitch = -20f32.to_radians();
        self.position = c - self.forward() * dist;
        self.speed = (r * 1.5).max(50.0);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_close_up_of_no_sense_is_the_camera_itself() {
        let c = super::FlyCamera::default();
        for (focus, from) in [
            (0.0, 5.0),
            (-1.0, 5.0),
            (f32::NAN, 5.0),
            (12.0, 1.0),
            (12.0, f32::NAN),
            (12.0, f32::INFINITY),
        ] {
            let seen = super::CloseUp { focus, from }.camera(&c);
            assert_eq!((seen.position, seen.fov_y), (c.position, c.fov_y));
        }
    }

    use super::*;
    use glam::Vec4Swizzles;

    #[test]
    fn a_rolled_camera_has_its_up_to_the_side_and_aim_finds_it() {
        let mut c = FlyCamera::default();
        // Along +X with the head's up to the right (-Y).
        c.aim(Vec3::X, Vec3::NEG_Y);
        assert!(
            (c.roll - std::f32::consts::FRAC_PI_2).abs() < 1e-5,
            "{}",
            c.roll
        );
        assert!((c.up() - Vec3::NEG_Y).length() < 1e-5);
        // What is over the camera in the world is then left of the picture.
        let above = c.view().transform_point3(Vec3::new(10.0, 0.0, 1.0));
        assert!(above.x < -0.9 && above.y.abs() < 1e-4, "{above}");
        c.aim(Vec3::new(0.0, 1.0, 1.0), Vec3::Z);
        assert!(c.roll.abs() < 1e-5 && (c.pitch - 45f32.to_radians()).abs() < 1e-5);
        let kept = c;
        c.aim(Vec3::ZERO, Vec3::Z);
        assert_eq!((c.yaw, c.pitch, c.roll), (kept.yaw, kept.pitch, kept.roll));
    }

    #[test]
    fn default_looks_along_x_with_z_up() {
        let c = FlyCamera::default();
        assert!((c.forward() - Vec3::X).length() < 1e-6);
        assert!((c.right() - Vec3::NEG_Y).length() < 1e-6);
    }

    #[test]
    fn moving_forward_follows_view() {
        let mut c = FlyCamera {
            speed: 10.0,
            ..FlyCamera::default()
        };
        c.update(
            &MoveInput {
                forward: true,
                ..MoveInput::default()
            },
            0.5,
        );
        assert!((c.position - Vec3::new(5.0, 0.0, 0.0)).length() < 1e-5);
        c.update(
            &MoveInput {
                up: true,
                fast: true,
                ..MoveInput::default()
            },
            1.0,
        );
        assert!((c.position.z - 50.0).abs() < 1e-4);
    }

    #[test]
    fn pitch_is_clamped() {
        let mut c = FlyCamera::default();
        c.rotate(0.0, -10_000.0, 0.01);
        assert!(c.pitch <= PITCH_LIMIT);
        assert!(c.forward().z > 0.99);
    }

    #[test]
    fn mouse_right_turns_right() {
        let mut c = FlyCamera::default();
        c.rotate(10.0, 0.0, 0.01);
        assert!(c.forward().y < 0.0);
    }

    #[test]
    fn reverse_z_maps_near_to_one() {
        let c = FlyCamera::default();
        let vp = c.view_projection(1.0);
        let near = vp * Vec3::new(1.0, 0.0, 0.0).extend(1.0);
        let far = vp * Vec3::new(1.0e6, 0.0, 0.0).extend(1.0);
        assert!((near.z / near.w - 1.0).abs() < 1e-4);
        assert!(far.z / far.w < 1e-5);
        assert!(near.xy().length() < 1e-4);
    }

    #[test]
    fn frame_puts_bounds_in_view() {
        let b = Aabb {
            min: Vec3::splat(100.0),
            max: Vec3::splat(140.0),
        };
        let mut c = FlyCamera::default();
        c.frame(&b);
        let p = c.view_projection(1.0) * b.center().extend(1.0);
        let ndc = p.xyz() / p.w;
        assert!(ndc.x.abs() < 1e-3 && ndc.y.abs() < 1e-3 && ndc.z > 0.0);
        assert!(c.position.distance(b.center()) > b.radius());
    }
}
