//! Collision layers (`SkyrimLayer` in nif.xml, the `COLL` records of
//! `Skyrim.esm`).
//!
//! Every Havok body carries a layer in its filter. Which layers collide is
//! data: each `COLL` record has its layer index (`BNAM`) and the layers it
//! collides with (`CNAM`). [`LayerMask::CHARACTER_DEFAULT`] is the
//! `L_CHARCONTROLLER` row of vanilla `Skyrim.esm`, used when the plugins
//! are not at hand; `sky-game` reads the row from the load order.
//!
//! A `COLL` record's `GNAM` flags say what the layer is: bit 0 marks a
//! trigger volume (`L_TRIGGER`, `L_ACTORZONE`, `L_GASTRAP`,
//! `L_TRAP_TRIGGER`, ...), bit 1 a sensor. A body on a trigger layer that
//! the character controller collides with reports the player entering and
//! leaving ([`Layers::trigger`]); [`Layers::role`] sorts the parts of a
//! model into statics, simulated bodies and trigger volumes.

use crate::build::Role;
use crate::collision::{Motion, Part};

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
    /// The parts of traps that strike.
    pub const TRAP: u8 = 14;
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

    /// Layers only characters collide with: `L_CHARCONTROLLER`,
    /// `L_STAIRHELPER` and the character-only collision layers 38 and 39
    /// (the clutter row of vanilla `COLL` leaves them out).
    /// TODO(unverified): from the vanilla `COLL` rows, not read from them.
    pub const CHARACTER_ONLY: LayerMask =
        LayerMask::of(&[layer::CHAR_CONTROLLER, layer::STAIR_HELPER, 38, 39]);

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

    /// The layers in both sets.
    pub const fn intersect(self, other: LayerMask) -> LayerMask {
        LayerMask(self.0 & other.0)
    }

    /// The trigger-volume layers of vanilla `Skyrim.esm` (`COLL` `GNAM`
    /// bit 0) the character controller collides with: `L_TRIGGER`,
    /// `L_ACTORZONE`, `L_GASTRAP`, `L_TRAP_TRIGGER` and layer 52 (unnamed
    /// in the built-in lists; its vanilla volumes are primitive boxes up
    /// to 15,000 units across, which must never be solid).
    pub const TRIGGER_DEFAULT: LayerMask = LayerMask::of(&[
        layer::TRIGGER,
        layer::ACTOR_ZONE,
        layer::GAS_TRAP,
        layer::TRAP_TRIGGER,
        52,
    ]);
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

/// The layers that decide what a model's parts become.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layers {
    /// What the character controller collides with.
    pub character: LayerMask,
    /// Trigger volumes that report the character (already limited to
    /// `character`).
    pub trigger: LayerMask,
}

impl Layers {
    /// `character` with the vanilla trigger layers it collides with.
    pub fn new(character: LayerMask) -> Layers {
        Layers::with_triggers(character, LayerMask::TRIGGER_DEFAULT)
    }

    /// `character` with `triggers` (the layers whose `COLL` record marks a
    /// trigger volume); only those the character collides with report it.
    pub fn with_triggers(character: LayerMask, triggers: LayerMask) -> Layers {
        Layers {
            character,
            trigger: triggers.intersect(character),
        }
    }

    /// What `part` becomes: nothing when it collides with nothing (the
    /// "no collision" flag) or is on a layer the character ignores; a
    /// trigger volume for a phantom or sensor layer the character
    /// triggers; a simulated body for a dynamic body, else a fixed
    /// collider (keyframed bodies at their rest pose).
    pub fn role(&self, part: &Part) -> Role {
        if part.no_collision {
            return Role::Skip;
        }
        // The COLL-derived mask decides first: it knows layers (52) the
        // built-in lists do not.
        if self.trigger.contains(part.layer) {
            return Role::Trigger;
        }
        if part.phantom || SENSOR_LAYERS.contains(part.layer) {
            return Role::Skip;
        }
        if !self.character.contains(part.layer) {
            return Role::Skip;
        }
        if part.motion == Motion::Dynamic {
            Role::Dynamic
        } else {
            Role::Static
        }
    }
}

impl Default for Layers {
    fn default() -> Self {
        Layers::new(LayerMask::CHARACTER_DEFAULT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(layer: u8, motion: Motion, phantom: bool) -> Part {
        Part {
            layer,
            motion,
            phantom,
            ..Part::default()
        }
    }

    #[test]
    fn a_trigger_layer_of_the_coll_records_is_a_trigger_whatever_the_list() {
        // The real masks name layer 52, which no built-in list knows.
        let l = Layers::with_triggers(
            LayerMask::of(&[layer::STATIC, 52]),
            LayerMask::of(&[layer::TRIGGER, 52]),
        );
        assert_eq!(l.role(&part(52, Motion::Fixed, false)), Role::Trigger);
        assert_eq!(l.role(&part(52, Motion::Fixed, true)), Role::Trigger);
        // Without the COLL records, layer 52 is still a trigger (its
        // vanilla volumes are huge primitive boxes: never solid).
        let l = Layers::new(LayerMask::of(&[layer::STATIC, 52]));
        assert_eq!(l.role(&part(52, Motion::Fixed, false)), Role::Trigger);
        assert_eq!(
            Layers::default().role(&part(52, Motion::Fixed, false)),
            Role::Trigger
        );
    }

    #[test]
    fn parts_become_statics_bodies_triggers_or_nothing() {
        let l = Layers::default();
        let role = |layer, motion, phantom| l.role(&part(layer, motion, phantom));
        assert_eq!(role(layer::STATIC, Motion::Fixed, false), Role::Static);
        assert_eq!(
            role(layer::ANIM_STATIC, Motion::Keyframed, false),
            Role::Static
        );
        assert_eq!(role(layer::CLUTTER, Motion::Dynamic, false), Role::Dynamic);
        // A fixed clutter body is a static.
        assert_eq!(role(layer::CLUTTER, Motion::Fixed, false), Role::Static);
        // Trigger volumes: phantom or body, on a trigger layer.
        assert_eq!(role(layer::TRIGGER, Motion::Fixed, true), Role::Trigger);
        assert_eq!(role(layer::TRIGGER, Motion::Fixed, false), Role::Trigger);
        assert_eq!(
            role(layer::TRAP_TRIGGER, Motion::Fixed, true),
            Role::Trigger
        );
        // Sensors that are not triggers, and layers the character ignores.
        assert_eq!(role(layer::WATER, Motion::Fixed, true), Role::Skip);
        assert_eq!(
            role(layer::ACOUSTIC_SPACE, Motion::Fixed, false),
            Role::Skip
        );
        assert_eq!(
            role(layer::DEBRIS_SMALL, Motion::Dynamic, false),
            Role::Skip
        );
        assert_eq!(
            role(layer::CHAR_CONTROLLER, Motion::Fixed, true),
            Role::Skip
        );
        // The flag switches everything off.
        let off = Part {
            no_collision: true,
            ..part(layer::STATIC, Motion::Fixed, false)
        };
        assert_eq!(l.role(&off), Role::Skip);
        let off = Part {
            no_collision: true,
            ..part(layer::TRIGGER, Motion::Fixed, true)
        };
        assert_eq!(l.role(&off), Role::Skip);
    }

    #[test]
    fn only_triggers_the_character_collides_with_report_it() {
        let only_static = LayerMask::of(&[layer::STATIC]);
        let l = Layers::with_triggers(only_static, LayerMask::TRIGGER_DEFAULT);
        assert_eq!(l.trigger, LayerMask(0));
        assert_eq!(
            l.role(&part(layer::TRIGGER, Motion::Fixed, true)),
            Role::Skip
        );
        // A mod's own trigger layer.
        let c = LayerMask::of(&[layer::STATIC, 60]);
        let l = Layers::with_triggers(c, LayerMask::of(&[60, 61]));
        assert_eq!(l.role(&part(60, Motion::Fixed, true)), Role::Trigger);
        assert!(!l.trigger.contains(61));
    }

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
