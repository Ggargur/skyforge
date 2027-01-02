//! The player's view: first person (the default, as in the game) or the
//! third-person camera behind the body, the mouse wheel zooming between
//! them.
//!
//! # Third person
//!
//! The camera orbits a pivot over the player's feet ([`PIVOT_HEIGHT`]),
//! looking where the player looks. It sits [`CameraSettings::distance`]
//! behind the pivot along the view, set by the zoom (0 nearest, 1
//! farthest) between `fVanityModeMinDist` and `fVanityModeMaxDist`, and
//! is moved over the shoulder by `fOverShoulderPosX` (to the right) and
//! `fOverShoulderPosZ` (up); with a weapon out by the `...Combat...`
//! settings instead, `fOverShoulderCombatAddY` bringing it nearer (a
//! negative value) or farther. A wall between the pivot and that spot
//! stops it short: a ray from the pivot through it, the camera
//! [`WALL_MARGIN`] in front of the hit ([`third_person_camera`]).
//!
//! # Zoom
//!
//! Each notch of the wheel moves the zoom by `fMouseWheelZoomIncrement`.
//! Zooming in past the nearest distance goes to first person; a notch
//! out of first person goes back to third person at the nearest
//! distance ([`View::wheel`]). The toggle key ([`View::toggle`]) keeps the
//! zoom.
//!
//! # Field of view
//!
//! The view model (the first person arms and what they hold) is drawn
//! with its own field of view, `fDefault1stPersonFOV` (the game's
//! `Skyrim.ini` setting; 80 by default), in its own depth range so it
//! never goes into a wall. The world is drawn with `fDefaultWorldFOV`
//! (65 by default, [`sky_render::DEFAULT_WORLD_FOV`]). Both are read from
//! the `[Display]` section of the player's `Skyrim.ini` and
//! `SkyrimPrefs.ini` ([`FovSettings`]). The fields of view are taken as
//! the horizontal angle of a 4:3 screen ([`vertical_fov`]).
//!
//! Unverified: the settings' defaults when the load order sets none (the
//! community's `Skyrim.ini` defaults); the pivot height; which way each
//! over-the-shoulder offset goes; a ray where the game sweeps a sphere;
//! the 4:3 reading of the field of view.

use glam::Vec3;
use sky_render::{DEFAULT_WORLD_FOV, FlyCamera};
use sky_runtime::actor_bodies::CameraShake;
use sky_world::World;

/// Height of the third-person camera's pivot over the feet (units).
pub const PIVOT_HEIGHT: f32 = 110.0;
/// How far in front of a wall the camera stops (units).
pub const WALL_MARGIN: f32 = 12.0;
/// The view model's field of view when nothing sets it: the game's
/// `fDefault1stPersonFOV` default (degrees, horizontal at 4:3).
pub const DEFAULT_VIEW_MODEL_FOV: f32 = 80.0;

/// The third-person camera's settings (see the module docs).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraSettings {
    /// `fOverShoulderPosX`, `fOverShoulderPosZ`: right and up of the
    /// pivot.
    pub shoulder: (f32, f32),
    /// `fOverShoulderCombatPosX`, `fOverShoulderCombatPosZ`,
    /// `fOverShoulderCombatAddY`: with a weapon out.
    pub combat: (f32, f32, f32),
    /// `fVanityModeMinDist`, `fVanityModeMaxDist`: the zoom's range.
    pub min_distance: f32,
    pub max_distance: f32,
    /// `fMouseWheelZoomIncrement`: one notch of the wheel.
    pub zoom_step: f32,
    /// `fDefault1stPersonFOV` (degrees, horizontal at 4:3).
    pub view_model_fov: f32,
}

impl Default for CameraSettings {
    /// The community's `Skyrim.ini` defaults.
    fn default() -> Self {
        CameraSettings {
            shoulder: (30.0, -10.0),
            combat: (30.0, -10.0, 0.0),
            min_distance: 155.0,
            max_distance: 600.0,
            zoom_step: 0.075,
            view_model_fov: DEFAULT_VIEW_MODEL_FOV,
        }
    }
}

/// The settings [`CameraSettings`] reads, in its field order.
pub const SETTING_NAMES: [&str; 9] = [
    "fOverShoulderPosX",
    "fOverShoulderPosZ",
    "fOverShoulderCombatPosX",
    "fOverShoulderCombatPosZ",
    "fOverShoulderCombatAddY",
    "fVanityModeMinDist",
    "fVanityModeMaxDist",
    "fMouseWheelZoomIncrement",
    "fDefault1stPersonFOV",
];

impl CameraSettings {
    /// The settings from `values` ([`SETTING_NAMES`] in order), the
    /// defaults for those missing or not finite.
    pub fn from_values(values: &[Option<f32>]) -> CameraSettings {
        let d = CameraSettings::default();
        let v = |i: usize, or: f32| {
            values
                .get(i)
                .copied()
                .flatten()
                .filter(|x| x.is_finite())
                .unwrap_or(or)
        };
        let min_distance = v(5, d.min_distance).max(0.0);
        CameraSettings {
            shoulder: (v(0, d.shoulder.0), v(1, d.shoulder.1)),
            combat: (v(2, d.combat.0), v(3, d.combat.1), v(4, d.combat.2)),
            min_distance,
            max_distance: v(6, d.max_distance).max(min_distance),
            zoom_step: v(7, d.zoom_step).abs().max(1e-3),
            view_model_fov: v(8, d.view_model_fov).clamp(20.0, 150.0),
        }
    }

    /// The settings the load order sets (`GMST`), the defaults for the
    /// rest.
    pub fn read(world: &World<'_>) -> CameraSettings {
        CameraSettings::from_values(&sky_world::settings::float_settings(world, &SETTING_NAMES))
    }

    /// How far behind the pivot the camera sits at `zoom` (0..=1).
    pub fn distance(&self, zoom: f32) -> f32 {
        self.min_distance + zoom.clamp(0.0, 1.0) * (self.max_distance - self.min_distance)
    }
}

pub use sky_render::vertical_fov;

/// The fields of view the player's `ini` sets (`[Display]`, degrees,
/// horizontal at 4:3), which the game's own settings do not hold.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FovSettings {
    /// `fDefaultWorldFOV`.
    pub world: f32,
    /// `fDefault1stPersonFOV`; `None` when the ini gives none.
    pub first_person: Option<f32>,
}

impl Default for FovSettings {
    fn default() -> Self {
        FovSettings {
            world: DEFAULT_WORLD_FOV,
            first_person: None,
        }
    }
}

impl FovSettings {
    /// The values `text` sets (a later line goes over an earlier one, so
    /// `SkyrimPrefs.ini` goes after `Skyrim.ini`); what is not a finite
    /// number is as if absent, the rest kept within 20 to 150 (ours).
    pub fn from_ini(text: &str) -> FovSettings {
        let values = crate::settings::ini_values(text);
        let read = |key: &str| {
            let v = values.get(key).and_then(|v| v.parse::<f32>().ok());
            v.filter(|v| v.is_finite()).map(|v| v.clamp(20.0, 150.0))
        };
        FovSettings {
            world: read("display/fdefaultworldfov").unwrap_or(DEFAULT_WORLD_FOV),
            first_person: read("display/fdefault1stpersonfov"),
        }
    }
}

/// A zoom given from outside (a command line option): clamped to
/// 0..=1, the default when it is not a number.
pub fn clamp_zoom(zoom: f32) -> f32 {
    if zoom.is_finite() {
        zoom.clamp(0.0, 1.0)
    } else {
        View::default().zoom
    }
}

/// First or third person, and the zoom (see the module docs).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    pub third_person: bool,
    /// 0 nearest, 1 farthest.
    pub zoom: f32,
}

impl Default for View {
    /// First person, as a new game starts.
    fn default() -> Self {
        View {
            third_person: false,
            zoom: 0.5,
        }
    }
}

impl View {
    /// The toggle key: first person to third and back.
    pub fn toggle(&mut self) {
        self.third_person = !self.third_person;
    }

    /// `notches` of the mouse wheel (positive: toward the player).
    pub fn wheel(&mut self, notches: f32, step: f32) {
        if notches == 0.0 || !notches.is_finite() || !step.is_finite() {
            return;
        }
        if !self.third_person {
            if notches < 0.0 {
                self.third_person = true;
                self.zoom = 0.0;
            }
            return;
        }
        let z = self.zoom - notches * step;
        if z < 0.0 && self.zoom <= 0.0 {
            self.third_person = false;
        }
        self.zoom = z.clamp(0.0, 1.0);
    }
}

/// The third-person view of a player whose eye is `eye` (its position,
/// yaw and pitch) and whose feet are at `feet`, at `zoom`, with a weapon
/// out (`combat`) or not; `wall` is how far a ray from a point along a
/// direction goes before it meets the world, within a distance
/// (`None`: nothing there).
pub fn third_person_camera(
    eye: &FlyCamera,
    feet: Vec3,
    settings: &CameraSettings,
    zoom: f32,
    combat: bool,
    wall: &dyn Fn(Vec3, Vec3, f32) -> Option<f32>,
) -> FlyCamera {
    let pivot = feet + Vec3::Z * PIVOT_HEIGHT;
    let (side, up, add) = if combat {
        settings.combat
    } else {
        (settings.shoulder.0, settings.shoulder.1, 0.0)
    };
    let back = (settings.distance(zoom) + add).max(0.0);
    let want = pivot - eye.forward() * back + eye.right() * side + Vec3::Z * up;
    let to = want - pivot;
    let len = to.length();
    let position = match (len > 1e-3).then(|| wall(pivot, to / len, len)).flatten() {
        Some(hit) if hit < len => pivot + to / len * (hit - WALL_MARGIN).max(0.0),
        _ => want,
    };
    FlyCamera { position, ..*eye }
}

/// Where the crosshair's ray starts: on the line through the screen's
/// centre (from the camera at `camera` along `forward`), level with the
/// player's `eye`, so that what stands between the camera and the player
/// is not met and reach is counted from the player. The eye itself in
/// first person.
pub fn crosshair_origin(camera: Vec3, eye: Vec3, forward: Vec3) -> Vec3 {
    camera + forward * (eye - camera).dot(forward).max(0.0)
}

/// How far the view swings at strength 1, in radians, and how fast (Hz).
/// TODO(unverified): no public source gives the motion of
/// `Game.ShakeCamera`; chosen by eye.
const SHAKE_ANGLE: f32 = 0.03;
const SHAKE_YAW_HZ: f32 = 11.0;
const SHAKE_PITCH_HZ: f32 = 17.0;

/// `camera` as it is drawn while `shake` runs: turned to and fro about
/// where it looks. What the player aims at does not move.
pub fn shaken(mut camera: FlyCamera, shake: Option<CameraShake>) -> FlyCamera {
    if let Some(s) = shake {
        let swing = |hz: f32| (s.elapsed * hz * std::f32::consts::TAU).sin();
        camera.yaw += SHAKE_ANGLE * s.strength * swing(SHAKE_YAW_HZ);
        camera.pitch += SHAKE_ANGLE * s.strength * swing(SHAKE_PITCH_HZ);
    }
    camera
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eye() -> FlyCamera {
        FlyCamera {
            position: Vec3::new(0.0, 0.0, 120.0),
            ..FlyCamera::default()
        }
    }

    fn open(_: Vec3, _: Vec3, _: f32) -> Option<f32> {
        None
    }

    #[test]
    fn the_camera_sits_behind_and_over_the_shoulder() {
        let s = CameraSettings::default();
        let c = third_person_camera(&eye(), Vec3::ZERO, &s, 0.0, false, &open);
        assert_eq!(
            c.position,
            Vec3::new(-s.min_distance, -30.0, PIVOT_HEIGHT - 10.0),
            "looking along +x the right is -y"
        );
        assert_eq!((c.yaw, c.pitch), (0.0, 0.0));
        let far = third_person_camera(&eye(), Vec3::ZERO, &s, 1.0, false, &open);
        assert_eq!(far.position.x, -s.max_distance);
        // Looking down, it rises behind.
        let down = FlyCamera {
            pitch: -0.5,
            ..eye()
        };
        let c = third_person_camera(&down, Vec3::ZERO, &s, 0.5, false, &open);
        assert!(c.position.z > PIVOT_HEIGHT);
        // With a weapon out: the combat offsets.
        let combat = CameraSettings {
            combat: (0.0, 20.0, -55.0),
            ..s
        };
        let c = third_person_camera(&eye(), Vec3::ZERO, &combat, 0.0, true, &open);
        assert_eq!(
            c.position,
            Vec3::new(-(s.min_distance - 55.0), 0.0, PIVOT_HEIGHT + 20.0)
        );
    }

    #[test]
    fn the_crosshair_s_ray_starts_level_with_the_player_on_the_camera_s_line() {
        let s = CameraSettings::default();
        let f = eye().forward();
        assert_eq!(
            crosshair_origin(eye().position, eye().position, f),
            eye().position
        );
        for zoom in [0.0, 1.0] {
            let c = third_person_camera(&eye(), Vec3::ZERO, &s, zoom, false, &open);
            let o = crosshair_origin(c.position, eye().position, f);
            assert_eq!(o.x, eye().position.x, "level with the eye");
            assert_eq!(o.truncate().y, c.position.y, "on the camera's line");
            assert_eq!(o.z, c.position.z);
        }
    }

    #[test]
    fn a_wall_stops_the_camera_in_front_of_it() {
        let s = CameraSettings {
            shoulder: (0.0, 0.0),
            ..CameraSettings::default()
        };
        // A wall 100 units behind the pivot.
        let wall = |from: Vec3, dir: Vec3, max: f32| {
            assert_eq!(from, Vec3::Z * PIVOT_HEIGHT, "cast from the pivot");
            let t = (-100.0 - from.x) / dir.x;
            (t >= 0.0 && t <= max).then_some(t)
        };
        let c = third_person_camera(&eye(), Vec3::ZERO, &s, 1.0, false, &wall);
        assert!(
            (c.position.x - (-100.0 + WALL_MARGIN)).abs() < 1e-3,
            "{c:?}"
        );
        // A wall beyond the camera changes nothing.
        let far = |_: Vec3, _: Vec3, max: f32| Some(max + 10.0);
        let c = third_person_camera(&eye(), Vec3::ZERO, &s, 0.0, false, &far);
        assert_eq!(c.position.x, -s.min_distance);
        // Against the wall: at the pivot, not behind it.
        let touching = |_: Vec3, _: Vec3, _: f32| Some(2.0);
        let c = third_person_camera(&eye(), Vec3::ZERO, &s, 0.0, false, &touching);
        assert_eq!(c.position, Vec3::Z * PIVOT_HEIGHT);
    }

    #[test]
    fn the_wheel_zooms_between_first_and_third_person() {
        let step = 0.25;
        let mut v = View::default();
        assert!(!v.third_person, "first person by default");
        v.wheel(1.0, step);
        assert!(!v.third_person, "zooming in in first person stays");
        v.wheel(-1.0, step);
        assert!(v.third_person);
        assert_eq!(v.zoom, 0.0, "out of first person: the nearest");
        v.wheel(-2.0, step);
        assert_eq!(v.zoom, 0.5);
        v.wheel(-10.0, step);
        assert_eq!(v.zoom, 1.0, "no farther than the farthest");
        v.wheel(4.0, step);
        assert_eq!(v.zoom, 0.0);
        assert!(v.third_person, "at the nearest, not yet past it");
        v.wheel(1.0, step);
        assert!(!v.third_person, "past the nearest: first person");
        v.toggle();
        assert!(v.third_person);
    }

    #[test]
    fn settings_fall_back_to_the_defaults() {
        let d = CameraSettings::default();
        assert_eq!(CameraSettings::from_values(&[]), d);
        let mut values = vec![None; SETTING_NAMES.len()];
        values[5] = Some(100.0);
        values[6] = Some(50.0);
        values[8] = Some(90.0);
        let s = CameraSettings::from_values(&values);
        assert_eq!((s.min_distance, s.max_distance), (100.0, 100.0));
        assert_eq!(s.view_model_fov, 90.0);
        assert_eq!(s.distance(0.5), 100.0);
        // 90 horizontal at 4:3 is about 73.7 vertical.
        assert!((vertical_fov(90.0).to_degrees() - 73.74).abs() < 0.01);
    }

    #[test]
    fn the_ini_s_fields_of_view_are_honoured() {
        assert_eq!(FovSettings::from_ini(""), FovSettings::default());
        // `SkyrimPrefs.ini`'s text follows `Skyrim.ini`'s.
        let f = FovSettings::from_ini(
            "[Display]\nfDefaultWorldFOV=90\nfDefault1stPersonFOV=70\n\
             [Display]\nfDefaultWorldFOV = 75 ; wide\n",
        );
        assert_eq!((f.world, f.first_person), (75.0, Some(70.0)));
        let outside = FovSettings::from_ini("[Camera]\nfDefaultWorldFOV=90\n");
        assert_eq!(outside, FovSettings::default());
        for bad in ["", "nan", "inf", "-inf", "wide"] {
            let text = format!("[Display]\nfDefaultWorldFOV={bad}\nfDefault1stPersonFOV={bad}");
            assert_eq!(
                FovSettings::from_ini(&text),
                FovSettings::default(),
                "{bad}"
            );
        }
        for (given, kept) in [("0", 20.0), ("-90", 20.0), ("1e30", 150.0)] {
            let text = format!("[Display]\nfDefaultWorldFOV={given}");
            assert_eq!(FovSettings::from_ini(&text).world, kept, "{given}");
        }
    }

    #[test]
    fn values_that_are_not_numbers_fall_back_too() {
        let d = CameraSettings::default();
        let bad = vec![Some(f32::NAN); SETTING_NAMES.len()];
        assert_eq!(CameraSettings::from_values(&bad), d);
        let inf = vec![Some(f32::INFINITY); SETTING_NAMES.len()];
        assert_eq!(CameraSettings::from_values(&inf), d);
        assert_eq!(clamp_zoom(f32::NAN), View::default().zoom);
        assert_eq!(clamp_zoom(f32::INFINITY), View::default().zoom);
        assert_eq!(clamp_zoom(3.0), 1.0);
        assert_eq!(clamp_zoom(-1.0), 0.0);
        let mut v = View {
            third_person: true,
            zoom: 0.5,
        };
        v.wheel(f32::NAN, 0.075);
        v.wheel(1.0, f32::NAN);
        assert_eq!(v.zoom, 0.5);
    }
}
