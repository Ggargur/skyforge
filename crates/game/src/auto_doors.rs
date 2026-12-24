//! Load doors one walks through: a `DOOR` with the Automatic flag is "an
//! area in the environment that's activated when the player enters the
//! defined space rather than manually" (CK wiki "Door"). Its model,
//! `AutoLoadMarker01.nif`, is editor shapes only, so the crosshair never
//! reaches it.
//!
//! [`AutoDoors::step`] gives the door the player walked into this frame;
//! the session then activates it as the activate key would, so
//! `OnActivate`, `BlockActivation`, locks and the trip itself go the same
//! way. Whether activation is switched off does not matter: the player
//! does not press anything.
//!
//! A door only goes off for a player seen outside its area the frame
//! before. Someone who arrives in one, loads a save in one, or has one
//! enabled or loaded around him must leave it first
//! ([`AutoDoors::forget`] on every arrival and load).
//!
//! TODO(unverified): no public source gives the area. It is a sphere of
//! [`AREA_RADIUS`] times the reference's scale around the door, measured to
//! the player's feet. What it rests on: the marker has spheres of radius
//! 300 and 700 (its other shape is three axes of 128); of the masters' 315
//! automatic load doors (all of the three `AutoLoadDoor` bases), 243 let the
//! player out 600 to 750 units away and six within 300 (0 twice, 48, 125,
//! 275 and 287), the next at 304; and the Creation Kit's startup warnings
//! (CK wiki "Creation Kit Startup Errors") call teleport markers 0 to 324
//! units from an automatic door "too close". The base's `OBND`, 600 to each
//! side, reaches as far as the arrival spots themselves.

use std::collections::{HashMap, HashSet};

use glam::{Mat4, Vec3};
use sky_loadorder::GlobalFormId;
use sky_world::{DOOR_AUTOMATIC, World, door_flags};

/// The radius of an automatic door's area at scale 1 (see the module docs).
pub const AREA_RADIUS: f32 = 300.0;

/// Which automatic doors the player was outside of.
#[derive(Debug, Default)]
pub struct AutoDoors {
    outside: HashSet<GlobalFormId>,
    /// The frame before's set, its room used again.
    spare: HashSet<GlobalFormId>,
    /// Whether each door base looked at is automatic (the records do not
    /// change).
    bases: HashMap<GlobalFormId, bool>,
}

impl AutoDoors {
    /// The player was put somewhere: the doors around him count as entered.
    pub fn forget(&mut self) {
        self.outside.clear();
    }

    /// One frame with the player's feet at `feet`, `doors` being the shown
    /// load doors (reference, base, where each stands): the automatic door
    /// he walked into, the nearest of several.
    pub fn step(
        &mut self,
        world: &World<'_>,
        feet: Vec3,
        doors: impl Iterator<Item = (GlobalFormId, GlobalFormId, Mat4)>,
    ) -> Option<GlobalFormId> {
        let mut entered: Option<(GlobalFormId, f32)> = None;
        self.spare.clear();
        for (door, base, at) in doors {
            let automatic = *self
                .bases
                .entry(base)
                .or_insert_with(|| door_flags(world, base) & DOOR_AUTOMATIC != 0);
            if !automatic {
                continue;
            }
            let distance = feet.distance(at.w_axis.truncate());
            let radius = AREA_RADIUS * at.x_axis.truncate().length();
            // A hostile placement: no area at all.
            if !distance.is_finite() || !radius.is_finite() {
                continue;
            }
            if distance <= radius {
                if self.outside.contains(&door) && entered.is_none_or(|(_, d)| distance < d) {
                    entered = Some((door, distance));
                }
            } else {
                self.spare.insert(door);
            }
        }
        std::mem::swap(&mut self.outside, &mut self.spare);
        entered.map(|(door, _)| door)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_world::testutil::doors_world;

    fn g(n: u32) -> GlobalFormId {
        GlobalFormId::new(0, n)
    }

    const AUTO: u32 = 0xA0;
    const PLAIN: u32 = 0xA1;

    fn doors() -> AutoDoors {
        AutoDoors {
            bases: HashMap::from([(g(AUTO), true), (g(PLAIN), false)]),
            ..AutoDoors::default()
        }
    }

    /// One frame with the feet at `x`, past a door at the origin.
    fn at(d: &mut AutoDoors, x: f32, shown: &[(u32, u32, f32)]) -> Option<GlobalFormId> {
        let world = doors_world().expect("fixture");
        let shown = shown
            .iter()
            .map(|&(door, base, scale)| (g(door), g(base), Mat4::from_scale(Vec3::splat(scale))));
        d.step(&world, Vec3::new(x, 0.0, 0.0), shown)
    }

    #[test]
    fn it_goes_off_when_entered_and_again_only_after_leaving() {
        let (mut d, door) = (doors(), [(1, AUTO, 1.0)]);
        assert_eq!(at(&mut d, 500.0, &door), None);
        assert_eq!(at(&mut d, AREA_RADIUS, &door), Some(g(1)));
        assert_eq!(at(&mut d, 0.0, &door), None, "still in it");
        assert_eq!(at(&mut d, 301.0, &door), None);
        assert_eq!(at(&mut d, 200.0, &door), Some(g(1)));
    }

    #[test]
    fn one_who_is_put_in_the_area_or_has_it_appear_around_him_stays() {
        let (mut d, door) = (doors(), [(1, AUTO, 1.0)]);
        // The first frame: a new session, a new cell.
        assert_eq!(at(&mut d, 10.0, &door), None);
        assert_eq!(at(&mut d, 10.0, &door), None);
        // Disabled (not shown), then enabled under him.
        assert_eq!(at(&mut d, 500.0, &door), None);
        assert_eq!(at(&mut d, 10.0, &[]), None);
        assert_eq!(at(&mut d, 10.0, &door), None);
        // Seen outside, then put inside by a trip or a load.
        assert_eq!(at(&mut d, 500.0, &door), None);
        d.forget();
        assert_eq!(at(&mut d, 10.0, &door), None);
    }

    #[test]
    fn the_area_takes_the_references_scale_and_only_automatic_doors_have_one() {
        let mut d = doors();
        let shown = [(1, AUTO, 0.5), (2, PLAIN, 1.0)];
        assert_eq!(at(&mut d, 500.0, &shown), None);
        assert_eq!(at(&mut d, 200.0, &shown), None);
        assert_eq!(at(&mut d, 150.0, &shown), Some(g(1)));
        // A hostile scale or position: nothing goes off.
        for scale in [f32::NAN, f32::INFINITY, -1.0, 0.0] {
            assert_eq!(at(&mut d, 10.0, &[(3, AUTO, scale)]), None, "{scale}");
        }
        assert_eq!(at(&mut d, f32::NAN, &shown), None);
    }

    #[test]
    fn of_two_entered_at_once_the_nearer_goes_off() {
        let mut d = doors();
        let shown = [(1, AUTO, 1.0), (2, AUTO, 2.0)];
        assert_eq!(at(&mut d, 900.0, &shown), None);
        assert_eq!(at(&mut d, 100.0, &shown), Some(g(1)));
    }
}
