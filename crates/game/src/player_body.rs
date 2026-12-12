//! The player's body in third person: its look (the player's `NPC_`
//! record, `Player` 0x7, with the weapons it carries), where the camera
//! looks at it from, and the graph's hand types for what it holds.
//!
//! The body is the player's race's skeleton and behavior project, played
//! by [`crate::player_graph`]; the host draws it under [`PLAYER_KEY`]
//! where the player's feet are, facing where the camera faces.
//!
//! The third-person camera orbits a pivot over the feet: [`PIVOT_HEIGHT`]
//! up, [`CAMERA_DISTANCE`] behind along the view and [`CAMERA_SIDE`] to
//! the right (over the shoulder).
//!
//! Unverified: the camera's distances (the original's
//! `fOverShoulder...` and `fVanityMode...` settings are not read); the
//! camera does not stop at walls; the body shows the record's look (its
//! race's skin and head parts) and the weapons carried, not the armor
//! worn.

use glam::Vec3;
use sky_loadorder::GlobalFormId;
use sky_render::FlyCamera;
use sky_world::World;
use sky_world::actors::{Appearance, EquippedAmmo};

use crate::combat::Gear;
use crate::player_graph::{HAND_MAGIC, HAND_SHIELD, Hands};

/// The scene key of the player's body.
pub const PLAYER_KEY: &str = "actors/player";
/// The player's actor base and reference (`Player`, `PlayerRef`).
pub const PLAYER_BASE: u32 = 0x7;
pub const PLAYER_REF: u32 = 0x14;
/// Height of the camera's pivot over the feet (units).
pub const PIVOT_HEIGHT: f32 = 110.0;
/// How far behind the pivot the camera sits, and how far to the right.
pub const CAMERA_DISTANCE: f32 = 220.0;
pub const CAMERA_SIDE: f32 = 30.0;

/// The third-person view of a player whose eye is `eye` (its position,
/// yaw and pitch) and whose feet are at `feet`.
pub fn third_person_camera(eye: &FlyCamera, feet: Vec3) -> FlyCamera {
    let pivot = feet + Vec3::Z * PIVOT_HEIGHT;
    FlyCamera {
        position: pivot - eye.forward() * CAMERA_DISTANCE + eye.right() * CAMERA_SIDE,
        ..*eye
    }
}

/// The graph's hand type (`iRightHandType`, `iLeftHandType`) of a `WEAP`
/// animation type. The two lists number the one-handed weapons
/// differently (the graph: 1 dagger, 2 sword; the record: 1 sword,
/// 2 dagger) and the graph's 9 is a spell, its crossbow 12 (as the
/// community's behavior documentation lists them).
pub fn graph_hand_type(animation_type: u8) -> u8 {
    match animation_type {
        1 => 2,
        2 => 1,
        9 => 12,
        t => t,
    }
}

/// The hands the graph is told of for the player's gear: the bow when it
/// shoots, else its melee weapon (fists: 0) and in the left hand its
/// second weapon or its shield; a spell in a hand (`spells`: right,
/// left) replaces an empty one.
pub fn hands(gear: Option<&Gear>, ranged: bool, spells: [bool; 2]) -> Hands {
    let ty = |w: Option<&sky_world::actors::EquippedWeapon>| {
        w.map(|w| graph_hand_type(w.info.animation_type))
    };
    let Some(g) = gear else {
        return Hands {
            right: if spells[0] { HAND_MAGIC } else { 0 },
            left: if spells[1] { HAND_MAGIC } else { 0 },
        };
    };
    if ranged && let Some(bow) = ty(g.ranged.as_ref()) {
        return Hands {
            right: bow,
            left: 0,
        };
    }
    let right = ty(g.weapon.as_ref()).unwrap_or(if spells[0] { HAND_MAGIC } else { 0 });
    let two_handed = g.weapon.as_ref().is_some_and(|w| w.info.two_handed());
    let left = if two_handed {
        0
    } else if let Some(l) = ty(g.left.as_ref()) {
        l
    } else if g.shield().is_some() {
        HAND_SHIELD
    } else if spells[1] {
        HAND_MAGIC
    } else {
        0
    };
    Hands { right, left }
}

/// The player's look: its record's ([`World::actor_appearance`] of
/// `Player` placed as `PlayerRef`) with the weapons of `gear` in place of
/// the record's.
pub fn player_appearance(world: &World<'_>, gear: Option<&Gear>) -> Option<Appearance> {
    let mut a = world
        .actor_appearance(
            GlobalFormId::new(0, PLAYER_BASE),
            GlobalFormId::new(0, PLAYER_REF),
        )
        .ok()?;
    if let Some(g) = gear {
        a.weapon = g.weapon.clone();
        a.left = g.left.clone();
        a.ranged = match (&g.ranged, &g.ammo) {
            (Some(w), Some(ammo)) => Some((w.clone(), ammo.clone())),
            (Some(w), None) => Some((w.clone(), no_ammo())),
            _ => None,
        };
    }
    Some(a)
}

/// Ammunition for a bow carried without any (only its model is drawn).
fn no_ammo() -> EquippedAmmo {
    EquippedAmmo {
        form: GlobalFormId::new(0, 0),
        info: Default::default(),
        projectile: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_world::actors::{EquippedWeapon, WeaponInfo, WornArmor};

    fn weapon(animation_type: u8) -> EquippedWeapon {
        EquippedWeapon {
            form: GlobalFormId::new(0, 0x100 + u32::from(animation_type)),
            info: WeaponInfo {
                animation_type,
                ..Default::default()
            },
        }
    }

    #[test]
    fn the_camera_sits_behind_and_over_the_shoulder() {
        let eye = FlyCamera {
            position: Vec3::new(0.0, 0.0, 120.0),
            yaw: 0.0,
            pitch: 0.0,
            ..FlyCamera::default()
        };
        let c = third_person_camera(&eye, Vec3::ZERO);
        assert_eq!(
            c.position,
            Vec3::new(-CAMERA_DISTANCE, -CAMERA_SIDE, PIVOT_HEIGHT)
        );
        assert_eq!((c.yaw, c.pitch), (eye.yaw, eye.pitch));
        // Looking down, it rises behind.
        let down = FlyCamera { pitch: -0.5, ..eye };
        assert!(third_person_camera(&down, Vec3::ZERO).position.z > PIVOT_HEIGHT);
    }

    #[test]
    fn hand_types_follow_the_graph_s_numbering() {
        assert_eq!(graph_hand_type(1), 2, "sword");
        assert_eq!(graph_hand_type(2), 1, "dagger");
        assert_eq!(graph_hand_type(6), 6);
        assert_eq!(graph_hand_type(7), 7, "bow");
        assert_eq!(graph_hand_type(9), 12, "crossbow");
    }

    #[test]
    fn hands_of_the_gear() {
        assert_eq!(hands(None, false, [false; 2]), Hands::default());
        assert_eq!(
            hands(None, false, [true, true]),
            Hands {
                right: HAND_MAGIC,
                left: HAND_MAGIC
            }
        );
        let sword_and_shield = Gear {
            weapon: Some(weapon(1)),
            ranged: Some(weapon(7)),
            armor: vec![WornArmor {
                slots: sky_world::actors::SHIELD_SLOT,
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(
            hands(Some(&sword_and_shield), false, [false; 2]),
            Hands {
                right: 2,
                left: HAND_SHIELD
            }
        );
        assert_eq!(
            hands(Some(&sword_and_shield), true, [false; 2]),
            Hands { right: 7, left: 0 }
        );
        let dual = Gear {
            weapon: Some(weapon(3)),
            left: Some(weapon(2)),
            ..Default::default()
        };
        assert_eq!(
            hands(Some(&dual), false, [false, true]),
            Hands { right: 3, left: 1 }
        );
        let fists_and_spell = Gear::default();
        assert_eq!(
            hands(Some(&fists_and_spell), false, [false, true]),
            Hands {
                right: 0,
                left: HAND_MAGIC
            }
        );
    }
}
