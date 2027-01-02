//! Game units and Havok units.
//!
//! Havok works in metres; Skyrim's world in game units. The Creation Kit
//! wiki ("Unit") gives `hk × 69.99125 = game units` and 69.99125119 units
//! per metre; 128 units are 6 ft. Collision data in NIFs (`bhk*` blocks)
//! is stored in Havok units; node transforms (`NiNode`) and everything in
//! the plugins are game units.
//!
//! The collision world of this crate runs in Havok units, like the
//! original's, so rapier's default tolerances (tuned for metres) apply
//! unchanged. Every public API takes and returns game units.

use rapier3d::math::Vector;

/// Game units per Havok unit (metre).
pub const HAVOK_SCALE: f32 = 69.991_25;

/// Game units → Havok units.
pub fn to_havok(game: f32) -> f32 {
    game / HAVOK_SCALE
}

/// Havok units → game units.
pub fn to_game(havok: f32) -> f32 {
    havok * HAVOK_SCALE
}

/// A game-space point as a rapier vector in Havok units.
pub fn havok_point(p: glam::Vec3) -> Vector {
    Vector::new(to_havok(p.x), to_havok(p.y), to_havok(p.z))
}

/// A rapier vector in Havok units as a game-space point.
pub fn game_point(v: Vector) -> glam::Vec3 {
    glam::Vec3::new(to_game(v.x), to_game(v.y), to_game(v.z))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_metre_is_about_seventy_units() {
        assert!((to_game(1.0) - 69.991_25).abs() < 1e-4);
        assert!((to_havok(128.0) - 1.8288).abs() < 1e-3, "6 ft");
        let p = glam::Vec3::new(4096.0, -70.0, 1.0);
        assert!((game_point(havok_point(p)) - p).abs().max_element() < 1e-3);
    }
}
