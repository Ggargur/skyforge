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
//! ([`wants_up`]): the exit clip's root motion takes it off, held until
//! the clip ends ([`PlayerFurniture::rise`]), and it ends on a free spot
//! ([`crate::player_exit`]). The scripts hear what the graph raises while it is
//! seated (a woodchopping block's `ResourceFurnitureScript` registers for
//! the player's `AddToInventory`, which the chopping clip raises).
//!
//! Sitting down puts the weapons away, and none comes out until the
//! player is up ([`allowed_on_furniture`]).
//! TODO(unverified): the game sheathes before the walk to the furniture;
//! here the sheathe and the enter are told at once.
//!
//! A bed that is someone else's is refused ([`bed_refused`]): the HUD
//! says `sNoSleepInOwnedBed` and the player does not lie down. No crime
//! is added; a chair someone owns is sat on freely.
//!
//! Unverified: the game walks the player to the entry point first and
//! plays the enter from there; here it goes onto the marker at once and
//! the enter clip plays in place. The game also turns to third person on
//! some furniture only; here the body is shown on all of it.

use glam::Vec3;
use sky_ai::furniture::{Furniture, Marker, MarkerUse, Seat};
use sky_loadorder::GlobalFormId;
use sky_runtime::Runtime;

use crate::animation::Pose;
use crate::player::Act;
use crate::player_graph::PlayerGraph;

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
        // The player has no marker keyword: not the executioner's place.
        .filter(|(_, m)| m.kind != sky_ai::furniture::MarkerUse::Stand && m.keyword.is_none())
        .filter_map(|(i, m)| Some((u8::try_from(i).ok()?, m)))
        .filter(|(i, _)| free(*i))
        .min_by(|a, b| {
            a.1.entry
                .distance_squared(from)
                .total_cmp(&b.1.entry.distance_squared(from))
        })
        .map(|(i, _)| i)
}

/// How far from the player's feet a marker may be to be taken: the
/// radius `--sit 0` looks for a chair in, and far past any activation's
/// reach, so a request left over from elsewhere (another cell, another
/// game) never puts the player on a marker it cannot see.
///
/// Unverified: the game has no such limit; it walks the player to the
/// furniture it activated.
pub const SEAT_REACH: f32 = 2048.0;

/// Whether a marker at `at` is within [`SEAT_REACH`] of the player's feet.
pub fn within_reach(at: Vec3, feet: Vec3) -> bool {
    at.distance_squared(feet) <= SEAT_REACH * SEAT_REACH
}

/// The player's furniture state: a marker asked for, the marker it is on,
/// and the one it is getting up from.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PlayerFurniture {
    /// Furniture the player activated, to take a marker of, and the
    /// frames left to wait for its cell's furniture to be read.
    pub sit_request: Option<(GlobalFormId, u32)>,
    /// The marker the player is on.
    pub seated: Option<PlayerSeat>,
    /// Getting up: the marker it gets up from. The player is held until
    /// the exit clip ends ([`PlayerFurniture::rise`]).
    pub getting_up: Option<Marker>,
    /// The furniture the player's package sits it on
    /// ([`crate::ai`]'s player walk).
    pub by_package: Option<GlobalFormId>,
}

/// Where getting up has got to, after a graph update.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Rise {
    /// The exit clip has the player here (feet and yaw).
    Held(Vec3, f32),
    /// Up: the exit is over. Where its root motion ended, if it had one,
    /// and the marker left.
    Up {
        clip_end: Option<Vec3>,
        marker: Marker,
    },
}

impl PlayerFurniture {
    /// Whether the body is on (or getting off) a marker.
    pub fn busy(&self) -> bool {
        self.seated.is_some() || self.getting_up.is_some()
    }

    /// The furniture the player is on because its package put it there.
    pub fn package_seat(&self) -> Option<GlobalFormId> {
        let on = self.seated?.seat.furniture;
        (self.by_package == Some(on)).then_some(on)
    }

    /// The marker the body is on, or getting off.
    pub fn marker(&self) -> Option<Marker> {
        self.seated.map(|s| s.marker).or(self.getting_up)
    }

    /// The player gets up: returns the seat it was on, to release.
    pub fn stand_up(&mut self) -> Option<PlayerSeat> {
        let seat = self.seated.take()?;
        self.by_package = None;
        self.getting_up = Some(seat.marker);
        Some(seat)
    }

    /// Where getting up has got to, `None` when the player is not getting
    /// up. To be asked only after `graph` was advanced for this frame:
    /// before that it has not heard that the player stood up, and would
    /// say it is not busy.
    pub fn rise(&mut self, graph: Option<&mut PlayerGraph>) -> Option<Rise> {
        let marker = self.getting_up?;
        if let Some(g) = graph {
            if g.busy() {
                let (at, yaw) = g.placement().unwrap_or((marker.at, marker.yaw));
                return Some(Rise::Held(at, yaw));
            }
            self.getting_up = None;
            let clip_end = g.take_landing().map(|(at, _)| at);
            return Some(Rise::Up { clip_end, marker });
        }
        self.getting_up = None;
        Some(Rise::Up {
            clip_end: None,
            marker,
        })
    }

    /// Forgets the furniture: the player was moved away from it (a load,
    /// a door, a scripted move) or died. Returns the seat it was on, to
    /// release.
    pub fn forget(&mut self) -> Option<Seat> {
        let seat = self.seated.map(|s| s.seat);
        *self = PlayerFurniture::default();
        seat
    }
}

/// What the HUD says when the player is refused a bed someone else owns:
/// the vanilla `sNoSleepInOwnedBed`.
pub const OWNED_BED_TEXT: &str = "You cannot sleep in an owned bed.";

/// The text of [`OWNED_BED_TEXT`] in the load order (its own
/// `sNoSleepInOwnedBed`, else the vanilla English).
pub fn owned_bed_text(world: &sky_world::World<'_>, names: Option<&crate::names::Names>) -> String {
    names
        .and_then(|n| n.setting_texts(world, &["sNoSleepInOwnedBed"]).pop())
        .flatten()
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| OWNED_BED_TEXT.to_owned())
}

/// Whether the game refuses `seat` of the furniture reference
/// `furniture`: a bed (a sleep marker) that is someone else's, or a
/// faction's the player is not in at the rank. A bed rented from an
/// innkeeper is the player's: the rental script gives it
/// (`SetActorOwner`). Taking a bed adds no bounty: the player is only
/// told off (`sNoSleepInOwnedBed`), as in the game (UESP's trespass
/// crime is for rooms behind a locked door, not for beds).
pub fn bed_refused(rt: &mut Runtime, furniture: GlobalFormId, seat: &PlayerSeat) -> bool {
    if seat.marker.kind != MarkerUse::Sleep {
        return false;
    }
    let me = rt.player();
    rt.stolen_from(furniture, me).is_some()
}

/// Whether the player may do `act` while on (or getting off) furniture:
/// nothing that takes a weapon or a spell out, or crouches. Such an act
/// would take the graph out of its furniture states.
pub fn allowed_on_furniture(act: Act) -> bool {
    !matches!(
        act,
        Act::Attack
            | Act::Power
            | Act::Left
            | Act::Dual
            | Act::DualPower
            | Act::Block
            | Act::Draw
            | Act::Cast
            | Act::CastLeft
            | Act::Ready
            | Act::Sneak
    )
}

/// Whether the player gets up: it moves, jumps or activates again.
/// `settled`: it was already seated when the frame began; the frame that
/// seats it (a key still held from the walk to the chair) does not get
/// it up.
pub fn wants_up(settled: bool, moving: bool, jump: bool, activate: bool) -> bool {
    settled && (moving || jump || activate)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_ai::furniture::{MarkerUse, Side};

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
        idle.markers.clear();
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
        assert!(wants_up(true, true, false, false) && !wants_up(true, false, false, false));
        assert!(
            !wants_up(false, true, true, true),
            "the frame that seats it does not get it up"
        );
    }

    #[test]
    fn no_weapon_comes_out_on_furniture() {
        for act in [Act::Ready, Act::Attack, Act::Block, Act::Cast, Act::Sneak] {
            assert!(!allowed_on_furniture(act), "{act:?}");
        }
        for act in [
            Act::Unblock,
            Act::Release,
            Act::View,
            Act::Forward,
            Act::Jump,
        ] {
            assert!(allowed_on_furniture(act), "{act:?}");
        }
    }

    #[test]
    fn a_packages_seat_is_its_own_until_the_player_is_up() {
        let seat = PlayerSeat::of(&bench(), 0).expect("seat");
        let on = seat.seat.furniture;
        let mut state = PlayerFurniture {
            seated: Some(seat),
            ..PlayerFurniture::default()
        };
        // Taken by activation, or a request for other furniture.
        assert_eq!(state.package_seat(), None);
        state.by_package = Some(GlobalFormId(0x999));
        assert_eq!(state.package_seat(), None);
        state.by_package = Some(on);
        assert_eq!(state.package_seat(), Some(on));
        state.stand_up();
        assert_eq!((state.package_seat(), state.by_package), (None, None));
    }

    #[test]
    fn moving_away_or_dying_forgets_the_furniture() {
        let f = bench();
        let seat = PlayerSeat::of(&f, 0).expect("seat");
        let mut state = PlayerFurniture {
            by_package: None,
            sit_request: Some((GlobalFormId(0x600), 30)),
            seated: Some(seat),
            getting_up: None,
        };
        assert!(state.busy());
        assert_eq!(state.forget(), Some(seat.seat));
        assert_eq!(state, PlayerFurniture::default());
        assert!(!state.busy());
        // Getting up holds no seat (it was released) but is forgotten too.
        let mut up = PlayerFurniture {
            getting_up: Some(Marker::new(
                Vec3::ZERO,
                0.0,
                MarkerUse::Sit,
                sky_ai::furniture::Side::Front,
            )),
            ..PlayerFurniture::default()
        };
        assert!(up.busy());
        assert_eq!(up.forget(), None);
        assert!(up.getting_up.is_none());
    }

    #[test]
    fn a_marker_out_of_reach_is_not_taken() {
        let feet = Vec3::new(10.0, 20.0, 0.0);
        assert!(within_reach(feet + Vec3::X * 100.0, feet));
        assert!(within_reach(feet + Vec3::Y * SEAT_REACH, feet));
        assert!(!within_reach(feet + Vec3::Z * (SEAT_REACH + 1.0), feet));
        assert!(!within_reach(Vec3::new(40_000.0, -9_000.0, 0.0), feet));
    }
}
