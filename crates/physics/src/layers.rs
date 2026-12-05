//! Collision layers (`SkyrimLayer` in nif.xml, the `COLL` records of
//! `Skyrim.esm`).
//!
//! Every Havok body carries a layer in its filter. Which layers collide is
//! data: each `COLL` record has its layer index (`BNAM`) and the layers it
//! collides with (`CNAM`). [`LayerMask::CHARACTER_DEFAULT`] is the
//! `L_CHARCONTROLLER` row of vanilla `Skyrim.esm`, used when the plugins
//! are not at hand; `sky-game` reads the row from the load order.

/// Layer indices used by this crate.
pub mod layer {
    pub const UNIDENTIFIED: u8 = 0;
    pub const STATIC: u8 = 1;
    pub const ANIM_STATIC: u8 = 2;
    pub const TRANSPARENT: u8 = 3;
    pub const CLUTTER: u8 = 4;
    pub const WEAPON: u8 = 5;
    pub const TREES: u8 = 9;
    pub const PROPS: u8 = 10;
    pub const WATER: u8 = 11;
    pub const TRIGGER: u8 = 12;
    pub const TERRAIN: u8 = 13;
    pub const NONCOLLIDABLE: u8 = 15;
    pub const GROUND: u8 = 17;
    pub const DEBRIS_SMALL: u8 = 19;
    pub const DEBRIS_LARGE: u8 = 20;
    pub const ACOUSTIC_SPACE: u8 = 21;
    pub const ACTOR_ZONE: u8 = 22;
    pub const GAS_TRAP: u8 = 24;
    pub const INVISIBLE_WALL: u8 = 27;
    pub const CHAR_CONTROLLER: u8 = 30;
    pub const STAIR_HELPER: u8 = 31;
    pub const TRAP_TRIGGER: u8 = 54;
}

/// A set of layers (bit `i` = layer `i`; layers 64 and up never collide).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayerMask(pub u64);

impl LayerMask {
    /// `L_CHARCONTROLLER`'s `CNAM` list in vanilla `Skyrim.esm`.
    pub const CHARACTER_DEFAULT: LayerMask = LayerMask::of(&[
        0, 1, 2, 3, 4, 5, 6, 7, 9, 10, 11, 12, 13, 14, 16, 17, 20, 21, 22, 24, 26, 27, 28, 30, 31,
        33, 35, 38, 39, 40, 43, 44, 45, 46, 52, 54,
    ]);

    /// The mask of `layers`.
    pub const fn of(layers: &[u8]) -> LayerMask {
        let mut m = 0u64;
        let mut i = 0;
        while i < layers.len() {
            if layers[i] < 64 {
                m |= 1 << layers[i];
            }
            i += 1;
        }
        LayerMask(m)
    }

    pub fn contains(self, layer: u8) -> bool {
        layer < 64 && self.0 & (1 << layer) != 0
    }
}

/// Layers whose bodies report overlaps but never block (Havok phantoms
/// and trigger volumes): water, triggers, acoustic spaces, actor zones,
/// gas and trap triggers, and the "no collision" layer.
pub const SENSOR_LAYERS: LayerMask = LayerMask::of(&[
    layer::WATER,
    layer::TRIGGER,
    layer::NONCOLLIDABLE,
    layer::ACOUSTIC_SPACE,
    layer::ACTOR_ZONE,
    layer::GAS_TRAP,
    layer::TRAP_TRIGGER,
]);

/// Whether a fixed body on `layer` stops a character whose controller
/// collides with `character`: it must be in the controller's row and solid.
pub fn blocks_character(character: LayerMask, layer: u8) -> bool {
    character.contains(layer) && !SENSOR_LAYERS.contains(layer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn character_is_blocked_by_world_geometry_only() {
        let c = LayerMask::CHARACTER_DEFAULT;
        for l in [
            layer::STATIC,
            layer::ANIM_STATIC,
            layer::TREES,
            layer::TERRAIN,
            layer::GROUND,
            layer::INVISIBLE_WALL,
            layer::STAIR_HELPER,
        ] {
            assert!(blocks_character(c, l), "layer {l}");
        }
        for l in [
            layer::TRIGGER,
            layer::WATER,
            layer::NONCOLLIDABLE,
            layer::DEBRIS_SMALL,
            layer::ACOUSTIC_SPACE,
        ] {
            assert!(!blocks_character(c, l), "layer {l}");
        }
        assert!(!c.contains(200));
    }
}
