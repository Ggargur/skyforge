//! The item menus' view of the chosen item: its world model standing
//! still beside the list, over the stopped world and under the movie
//! ([`crate::Scene::set_item_view`]).
//!
//! A weapon is shown without its scabbard, the shapes under its model's
//! `Scb` node (the maintainer's report of the original's view).
//! TODO(unverified): no written source says so, nor whether a weapon lying
//! in the world or on a rack shows its own; those are drawn with it.
//!
//! The view's space has the eye at the origin looking along -Y with Z up.
//! The item's place and the light are the `Skyrim.ini` settings for a wide
//! screen as the STEP guide lists their defaults
//! (<https://stepmodifications.org/wiki/Guide:Skyrim_INI/Interface>, made
//! for the 2011 game): `fInventory3DItemPosX/Y/ZWide`,
//! `fInventory3DItemPosScaleWide`, `fInventory3DBoundRadiusScale` and
//! `fInventoryMenuLightX/Y/Z`, `fInventoryLightRadius`,
//! `fInventoryLightDiffuseColorR/G/B`, `fInventoryLightDimmerValue`.
//! The second light the guide lists (`fInventoryLight2Radius`) has a
//! radius of 0 and is left out.
//!
//! The pose is the model's `BSInvMarker` (nifxml). The game's item models
//! carry smaller zooms the smaller they are, which only makes sense when
//! every model is first brought to one size.
//!
//! TODO(unverified): no source says which way the eye looks (-Y is the way
//! that puts the INI's place before it with the light between them), the
//! size models are brought to (a radius of the two scales' product), the
//! field of view, the ambient light, or the order and sense of the
//! marker's turns (chosen as the one under which the game's swords stand
//! point up and its books and shields show their fronts).

use glam::{EulerRot, Mat3, Mat4, Vec3};

use crate::camera::FlyCamera;
use crate::lights::{Lighting, PointLight};
use crate::mesh::Aabb;
use crate::model::InvMarker;

/// Where the middle of the item stands.
pub const POSITION: Vec3 = Vec3::new(-22.0, -500.0, 12.0);

/// The radius a model is brought to: `BoundRadiusScale` (12.5) times
/// `ItemPosScaleWide` (1.5). TODO(unverified), see the module docs.
pub const RADIUS: f32 = 12.5 * 1.5;

/// Half the vertical field of view's tangent. TODO(unverified): ours, so
/// that a model of zoom 1 is a little under half the screen high.
const HALF_TAN: f32 = 1.0 / 12.0;

/// The zooms taken as they are (the game's lie within 0.15 to 3.5); ours,
/// against a file that says otherwise.
const ZOOMS: std::ops::RangeInclusive<f32> = 0.05..=4.0;

/// The eye of the item view.
pub fn camera() -> FlyCamera {
    FlyCamera {
        position: Vec3::ZERO,
        yaw: -std::f32::consts::FRAC_PI_2,
        pitch: 0.0,
        fov_y: 2.0 * HALF_TAN.atan(),
        ..FlyCamera::default()
    }
}

/// The item view's own light: the INI's, whatever the place's is.
pub fn lighting() -> Lighting {
    Lighting {
        fog: None,
        sun_color: Vec3::ZERO,
        ambient: Vec3::splat(0.3),
        ambient_cube: None,
        points: vec![PointLight {
            position: Vec3::new(100.0, -350.0, 100.0),
            color: Vec3::new(0.98, 0.95, 0.83) * 1.75,
            radius: 400.0,
            falloff: 1.0,
            flicker: None,
            emittance: None,
        }],
        image_space: None,
        ..Lighting::default()
    }
}

/// The turns given to a model that names no pose and would be seen end on:
/// the iron long sword's, which stands a blade along Y point up.
/// TODO(unverified): no source says what the game does then. 120 of the
/// game's item models are longer along Y than twice their other sides and
/// carry no marker (steel and orcish swords among them), and of the 302
/// such models with one, all but one turn that side away from the eye.
const UPRIGHT: [f32; 3] = [4.712, 0.0, 0.0];

/// Model → view space: the middle of `bounds` at [`POSITION`], the box's
/// half diagonal brought to [`RADIUS`] times the marker's zoom, turned as
/// the marker says (without one: as modelled, but one that would be seen
/// end on is stood up). None for bounds that are no
/// size.
pub fn transform(bounds: Aabb, marker: Option<InvMarker>) -> Option<Mat4> {
    let radius = (bounds.max - bounds.min).length() / 2.0;
    let center = bounds.center();
    if !(radius > 1e-3 && radius.is_finite() && center.is_finite()) {
        return None;
    }
    let zoom = marker
        .map(|m| m.zoom)
        .filter(|z| z.is_finite() && *z > 0.0)
        .map_or(1.0, |z| z.clamp(*ZOOMS.start(), *ZOOMS.end()));
    let size = bounds.max - bounds.min;
    let end_on = size.y > 2.0 * size.x.max(size.z);
    let [x, y, z] = marker.map_or(if end_on { UPRIGHT } else { [0.0; 3] }, |m| m.rotation);
    // About X first, then Y, then Z, each clockwise seen from its axis.
    let turn = Mat3::from_euler(EulerRot::ZYX, -z, -y, -x);
    Some(
        Mat4::from_translation(POSITION)
            * Mat4::from_mat3(turn)
            * Mat4::from_scale(Vec3::splat(RADIUS * zoom / radius))
            * Mat4::from_translation(-center),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxed(min: Vec3, max: Vec3) -> Aabb {
        Aabb { min, max }
    }

    #[test]
    fn every_size_stands_at_the_same_place_and_size() {
        for (at, half) in [(Vec3::ZERO, 2.0), (Vec3::new(30.0, -8.0, 4.0), 80.0)] {
            let b = boxed(at - Vec3::splat(half), at + Vec3::splat(half));
            let m = transform(b, None).expect("a size");
            assert!((m.transform_point3(b.center()) - POSITION).length() < 1e-3);
            let corner = m.transform_point3(b.max);
            assert!((corner.distance(POSITION) - RADIUS).abs() < 1e-3);
        }
    }

    #[test]
    fn the_marker_turns_and_zooms() {
        // The iron long sword's: it lies along Y in its file.
        let sword = InvMarker {
            rotation: [4.712, std::f32::consts::TAU, 0.0],
            zoom: 1.2,
        };
        let b = boxed(Vec3::splat(-10.0), Vec3::splat(10.0));
        let m = transform(b, Some(sword)).expect("a size");
        let tip = m.transform_vector3(Vec3::Y);
        assert!(tip.normalize().dot(Vec3::Z) > 0.999, "{tip}");
        let corner = m.transform_point3(b.max);
        assert!((corner.distance(POSITION) - RADIUS * 1.2).abs() < 1e-3);
    }

    #[test]
    fn a_blade_without_a_marker_is_not_seen_end_on() {
        let along = |b: Aabb| {
            transform(b, None)
                .expect("a size")
                .transform_vector3(Vec3::Y)
        };
        let blade = along(boxed(
            Vec3::new(-8.0, -20.0, -2.0),
            Vec3::new(8.0, 90.0, 2.0),
        ));
        assert!(blade.normalize().dot(Vec3::Z) > 0.999, "{blade}");
        // Anything else stands as modelled.
        let helmet = along(boxed(Vec3::splat(-9.0), Vec3::new(9.0, 11.0, 9.0)));
        assert!(helmet.normalize().dot(Vec3::Y) > 0.999, "{helmet}");
    }

    #[test]
    fn the_item_is_seen_right_of_the_middle_and_inside_the_screen() {
        let c = camera();
        let at = c.view_projection(16.0 / 9.0).project_point3(POSITION);
        assert!(at.x > 0.2 && at.x < 0.4 && at.y > 0.1 && at.y < 0.4, "{at}");
        // The largest the game's zooms reach still ends inside it.
        let top = POSITION + Vec3::Z * RADIUS * 1.38;
        let p = c.view_projection(16.0 / 9.0).project_point3(top);
        assert!(p.y < 1.0, "{p}");
    }

    #[test]
    fn hostile_bounds_and_markers_are_refused_or_tamed() {
        let b = boxed(Vec3::ZERO, Vec3::ONE);
        assert!(transform(boxed(Vec3::ONE, Vec3::ONE), None).is_none());
        for bad in [f32::NAN, f32::INFINITY] {
            assert!(transform(boxed(Vec3::splat(bad), Vec3::ONE), None).is_none());
        }
        for zoom in [f32::NAN, f32::INFINITY, -1.0, 0.0, 1e30] {
            let marker = InvMarker {
                rotation: [65.535; 3],
                zoom,
            };
            let m = transform(b, Some(marker)).expect("tamed");
            assert!(m.is_finite(), "{zoom}");
            assert!(m.transform_point3(Vec3::ONE).distance(POSITION) <= RADIUS * 4.0 + 1e-3);
        }
    }
}
