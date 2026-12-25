//! What a blow or an arrow meets in the world, and the shove it gives a
//! loose thing.

use glam::Vec3;
use rapier3d::prelude::{ColliderHandle, Ray, Vector};

use super::{CollisionWorld, TERRAIN_TAG};
use crate::units::{havok_point, to_game, to_havok};

/// What [`CollisionWorld::strike_ray`] met.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Struck {
    /// Where (game units).
    pub point: Vec3,
    /// The surface's normal there, against the ray.
    pub normal: Vec3,
    /// The landscape.
    pub terrain: bool,
    /// The Havok material of the part hit (see [`super::GroundHit`]); a
    /// loose body's is its shape's.
    pub material: Option<u32>,
    /// The collider, for [`CollisionWorld::shove`].
    pub collider: ColliderHandle,
}

impl CollisionWorld {
    /// The first solid thing along the ray within `max` units: the
    /// landscape, a placed instance or a loose body; no character,
    /// sensor or disabled collider.
    pub fn strike_ray(&self, origin: Vec3, dir: Vec3, max: f32) -> Option<Struck> {
        let dir = dir.try_normalize()?;
        if !(origin.is_finite() && max.is_finite() && max > 0.0) {
            return None;
        }
        let ray = Ray::new(havok_point(origin), Vector::new(dir.x, dir.y, dir.z));
        let (collider, hit) = self
            .queries()
            .cast_ray_and_get_normal(&ray, to_havok(max), true)?;
        let data = self.physics.colliders.get(collider)?.user_data;
        let n = hit.normal;
        Some(Struck {
            point: origin + dir * to_game(hit.time_of_impact),
            // A ray that starts inside has no normal.
            normal: Vec3::new(n.x, n.y, n.z).try_normalize().unwrap_or(-dir),
            terrain: data & TERRAIN_TAG != 0,
            material: self.material_of(collider, hit.subshape),
            collider,
        })
    }

    /// Shoves the loose body that owns `collider` at `at` along `dir`,
    /// as [`CollisionWorld::push`] does (game units and units a second;
    /// `mass` is what strikes). Nothing for what never moves.
    pub fn shove(
        &mut self,
        collider: ColliderHandle,
        dir: Vec3,
        speed: f32,
        mass: f32,
        at: Vec3,
    ) {
        let dir = Vector::new(dir.x, dir.y, dir.z);
        if !(dir.is_finite() && at.is_finite() && mass.is_finite() && mass > 0.0) {
            return;
        }
        self.push(collider, dir, to_havok(speed), mass, Some(havok_point(at)));
    }
}
