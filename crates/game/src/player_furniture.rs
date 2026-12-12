//! The player's furniture: activating a chair, a bed, a crafting station
//! or a woodchopping block takes one of its markers, and the player's
//! graph plays the enter, the idle and, when the player gets up, the exit
//! (the same clips the NPCs play: the idle tree's `ActionActivate` picks,
//! [`crate::idles`], else the table of [`crate::animation`]).
//!
//! The marker taken is the free one whose entry point is nearest the
//! player ([`choose_marker`]); it is reserved for the player so no NPC
//! takes it. The player's feet go onto the marker and it faces the
//! marker's heading; moving, jumping or activating again gets it up
//! ([`wants_up`]). The scripts hear what the graph raises while it is
//! seated (a woodchopping block's `ResourceFurnitureScript` registers for
//! the player's `AddToInventory`, which the chopping clip raises).
//!
//! Unverified: the game walks the player to the entry point first and
//! plays the enter from there; here it goes onto the marker at once and
//! the enter clip plays in place. The game also turns to third person on
//! some furniture only; here the body is shown on all of it.

use glam::Vec3;
use sky_ai::furniture::{Furniture, Marker, Seat};

use crate::animation::Pose;

/// The marker the player is on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerSeat {
    pub seat: Seat,
    pub marker: Marker,
    /// What the graph is told (the use, the side, a bedroll).
    pub pose: Pose,
}

impl PlayerSeat {
    /// The seat of `f`'s marker `index` (when it has one).
    pub fn of(f: &Furniture, index: u8) -> Option<PlayerSeat> {
        let marker = *f.markers.get(usize::from(index))?;
        Some(PlayerSeat {
            seat: Seat {
                furniture: f.reference,
                marker: index,
            },
            marker,
            pose: (marker.kind, marker.side, f.bedroll),
        })
    }
}

/// The free marker of `f` (`free` says which are) whose entry point is
/// nearest `from`; idle markers (standing) are not furniture to use.
pub fn choose_marker(f: &Furniture, from: Vec3, free: impl Fn(u8) -> bool) -> Option<u8> {
    f.markers
        .iter()
        .enumerate()
        .filter(|(_, m)| m.kind != sky_ai::furniture::MarkerUse::Stand)
        .filter_map(|(i, m)| Some((u8::try_from(i).ok()?, m)))
        .filter(|(i, _)| free(*i))
        .min_by(|a, b| {
            a.1.entry
                .distance_squared(from)
                .total_cmp(&b.1.entry.distance_squared(from))
        })
        .map(|(i, _)| i)
}

/// Whether the player gets up: it moves, jumps or activates again.
pub fn wants_up(moving: bool, jump: bool, activate: bool) -> bool {
    moving || jump || activate
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_ai::furniture::{MarkerUse, Side};
    use sky_loadorder::GlobalFormId;

    fn bench() -> Furniture {
        Furniture {
            reference: GlobalFormId(0x500),
            markers: vec![
                Marker::new(Vec3::new(0.0, 0.0, 0.0), 0.0, MarkerUse::Sit, Side::Front),
                Marker::new(Vec3::new(100.0, 0.0, 0.0), 0.0, MarkerUse::Sit, Side::Front),
                Marker::new(
                    Vec3::new(50.0, 0.0, 0.0),
                    0.0,
                    MarkerUse::Stand,
                    Side::Front,
                ),
            ],
            bedroll: false,
            keywords: Vec::new(),
            wait: 0.0,
        }
    }

    #[test]
    fn the_nearest_free_marker_is_taken() {
        let f = bench();
        let near_second = Vec3::new(160.0, 0.0, 0.0);
        assert_eq!(choose_marker(&f, near_second, |_| true), Some(1));
        assert_eq!(
            choose_marker(&f, near_second, |i| i != 1),
            Some(0),
            "the other one when taken"
        );
        assert_eq!(choose_marker(&f, Vec3::ZERO, |_| false), None);
        // An idle marker is never chosen, however near.
        let mut idle = bench();
        idle.markers.truncate(0);
        idle.markers
            .push(Marker::new(Vec3::ZERO, 0.0, MarkerUse::Stand, Side::Front));
        assert_eq!(choose_marker(&idle, Vec3::ZERO, |_| true), None);
    }

    #[test]
    fn a_seat_tells_the_graph_its_use_side_and_bedroll() {
        let mut f = bench();
        f.bedroll = true;
        f.markers[1] = Marker::new(Vec3::X, 1.0, MarkerUse::Sleep, Side::Left);
        let s = PlayerSeat::of(&f, 1).expect("seat");
        assert_eq!(s.pose, (MarkerUse::Sleep, Side::Left, true));
        assert_eq!(s.seat.furniture, GlobalFormId(0x500));
        assert_eq!(s.marker.at, Vec3::X);
        assert!(PlayerSeat::of(&f, 9).is_none());
        assert!(wants_up(true, false, false) && !wants_up(false, false, false));
    }
}
