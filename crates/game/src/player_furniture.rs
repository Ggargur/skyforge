//! The player's furniture: activating a chair, a bed, a crafting station
//! or a woodchopping block takes one of its markers, and the player's
//! graph plays the enter, the idle and, when the player gets up, the exit
//! (the same clips the NPCs play: the idle tree's `ActionActivate` picks,
//! [`crate::idles`], else the table of [`crate::animation`]).
//!
//! The marker taken is the free one with the allowed side whose entry
//! point is nearest the player ([`choose_marker`], [`entry_side`]); it is
//! reserved for the player so no NPC takes it, and that side's clips play.
//! The body goes to where the enter clip's root motion has it, beside the
//! furniture, and follows the clip onto the marker ([`GettingOn`]). Once
//! the enter is over, moving, jumping or activating again gets it up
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
//! TODO(unverified): no public source says whether the game walks, slides
//! or tweens the player to the start of the enter clip, how it picks a
//! side, or whether moving breaks the clip off. Ours: a short slide
//! ([`SLIDE_TIME`]), the nearest allowed side, and no getting up until the
//! enter is over.
//!
//! The benches' states raise `StartAnimatedCamera`: the view is then the
//! actor's camera bone until the player or its graph is up
//! ([`PlayerFurniture::hear`]).
//! On furniture with [`FORCE_FIRST_PERSON`] (the executioner's blocks are
//! the only two) the view is from the first person skeleton's camera bone,
//! its roll too ([`head_view`]), posed by the first person clips of the
//! files the graph plays ([`first_person_clips`]; `_1stperson` has all five
//! `AOExecutionee` clips), else from the posed head; the body is not drawn.
//! That camera looks up and rolled as UESP's picture of the block does
//! (`File:SR-quest-Unbound 12.jpg`, by eye). TODO(unverified): that the
//! original hides the whole body and lets the mouse turn the view from
//! there.
//!
//! Other furniture that raises nothing keeps the third-person view, which
//! is also what `FurnitureForce3rdPerson` asks, so that keyword is not
//! read. TODO(unverified): what chairs and the armor workbench without
//! either keyword show.

use std::f32::consts::{PI, TAU};

use glam::{Quat, Vec3};
use sky_ai::furniture::{Furniture, Marker, MarkerUse, Seat, Side};
use sky_hkx::graph::ClipSample;
use sky_loadorder::GlobalFormId;
use sky_runtime::Runtime;

use crate::animation::GRAPH_UP;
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
    /// The furniture has [`FORCE_FIRST_PERSON`].
    pub first_person: bool,
}

/// `FurnitureForce1stPerson` in `Skyrim.esm` (the default object `FFFP`,
/// UESP "Skyrim Mod:Mod File Format/DOBJ"): on such furniture the view is
/// the player's own, in first person.
pub const FORCE_FIRST_PERSON: GlobalFormId = GlobalFormId(0x000A_56D7);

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
            first_person: f.keywords.contains(&FORCE_FIRST_PERSON),
        })
    }
}

/// Where the player looks with its head posed `turn` from its `rest` (both
/// in the actor's space, where +Y is ahead): the way ahead and up.
pub fn head_view(turn: Quat, rest: Quat) -> (Vec3, Vec3) {
    let from_rest = turn * rest.inverse();
    (from_rest * Vec3::Y, from_rest * Vec3::Z)
}

/// The samples of `clips`, a third person graph's whose animations are
/// `third`, as the first person project's clips of the same file names
/// among `first`. A blend of part of the body is left out: its bone weights
/// are the other skeleton's. `None` when the first person has no clip for
/// the greater part of the pose.
pub fn first_person_clips(
    clips: &[ClipSample],
    third: &[String],
    first: &[String],
) -> Option<Vec<ClipSample>> {
    fn file(path: &str) -> &str {
        path.rsplit(['\\', '/']).next().unwrap_or(path)
    }
    let (mut all, mut had) = (0.0, 0.0);
    let mut out = Vec::new();
    for clip in clips.iter().filter(|c| c.mask.is_none() && c.weight > 0.0) {
        all += clip.weight;
        let Some(name) = third.get(clip.animation as usize).map(|p| file(p)) else {
            continue;
        };
        let found = first
            .iter()
            .position(|p| file(p).eq_ignore_ascii_case(name));
        if let Some(animation) = found.and_then(|i| u32::try_from(i).ok()) {
            had += clip.weight;
            out.push(ClipSample { animation, ..*clip });
        }
    }
    (had > all * 0.5).then_some(out)
}

/// `(ahead, up)` turned by the mouse: `yaw` radians to the left and
/// `pitch` up, about the view's own axes.
pub fn look_about(ahead: Vec3, up: Vec3, yaw: f32, pitch: f32) -> (Vec3, Vec3) {
    let turn = Quat::from_axis_angle(up.normalize_or(Vec3::Z), yaw);
    let right = (turn * ahead).cross(up).normalize_or(Vec3::X);
    let turn = Quat::from_axis_angle(right, pitch) * turn;
    (turn * ahead, turn * up)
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
            a.1.approach(from, |_| true)
                .1
                .distance_squared(from)
                .total_cmp(&b.1.approach(from, |_| true).1.distance_squared(from))
        })
        .map(|(i, _)| i)
}

/// The side a user at `from` enters `marker` from: the allowed one whose
/// entry point is nearest.
pub fn entry_side(marker: &Marker, from: Vec3) -> Side {
    marker.approach(from, |_| true).0
}

/// Seconds the body takes from where the player stood to where the enter
/// clip has it. TODO(unverified): our own choice (see the module docs).
pub const SLIDE_TIME: f32 = 0.35;

/// The longest slide: a start farther off (`--sit` across the room) is
/// taken at once. An activation's reach and an entry point fit well
/// inside. TODO(unverified): our own limit.
pub const SLIDE_REACH: f32 = 320.0;

/// Seconds after which getting on counts as over whatever the graph says:
/// an enter event no state takes must not hold the player for good.
const GETTING_ON_LIMIT: f32 = crate::animation::ENTER_TIMEOUT;

/// The player between taking a marker and the end of the enter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GettingOn {
    /// Feet and yaw before sitting.
    from: (Vec3, f32),
    /// Feet and yaw of the body now.
    pub at: (Vec3, f32),
    /// Seconds slid, and seconds since the marker was taken.
    slid: f32,
    age: f32,
}

impl GettingOn {
    pub fn new(feet: Vec3, yaw: f32) -> GettingOn {
        GettingOn {
            from: (feet, yaw),
            at: (feet, yaw),
            slid: 0.0,
            age: 0.0,
        }
    }

    /// A frame of it: `target` is where the enter clip has the body (the
    /// marker with no clip), `entering` that the graph is not on it yet
    /// ([`PlayerGraph::entering`]: a weapon being put away, or the exit of
    /// the furniture left fading out; the body stays), `busy` that the clip
    /// still moves it. False once it is over.
    pub fn advance(&mut self, target: (Vec3, f32), entering: bool, busy: bool, dt: f32) -> bool {
        self.age += dt;
        if entering && self.age < GETTING_ON_LIMIT {
            return true;
        }
        if self.slid == 0.0 && self.from.0.distance(target.0) > SLIDE_REACH {
            self.slid = SLIDE_TIME;
        }
        self.slid += dt;
        let t = (self.slid / SLIDE_TIME).min(1.0);
        let turn = (target.1 - self.from.1 + PI).rem_euclid(TAU) - PI;
        self.at = if t < 1.0 {
            (self.from.0.lerp(target.0, t), self.from.1 + turn * t)
        } else {
            target
        };
        (t < 1.0 || busy) && self.age < GETTING_ON_LIMIT
    }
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
    /// Still getting onto it. Not saved: a load finds the player standing.
    pub getting_on: Option<GettingOn>,
    /// Getting up: the marker it gets up from. The player is held until
    /// the exit clip ends ([`PlayerFurniture::rise`]).
    pub getting_up: Option<Marker>,
    /// The furniture the player's package sits it on
    /// ([`crate::ai`]'s player walk).
    pub by_package: Option<GlobalFormId>,
    /// The graph raised `StartAnimatedCamera` ([`PlayerFurniture::hear`]):
    /// the view is the actor's camera bone until the player or its graph is
    /// up. Not saved, as the furniture itself is not.
    pub animated_camera: bool,
    /// That view this frame: its place, yaw and pitch.
    pub bone_view: Option<(Vec3, f32, f32)>,
    /// The furniture taken keeps the view in first person, until the
    /// player is up.
    pub first_person: bool,
    /// The first person view there this frame: its place, the way it looks, its
    /// up and the body's yaw.
    pub head_view: Option<(Vec3, Vec3, Vec3, f32)>,
    /// The camera's yaw and pitch before the seat was taken, for a player
    /// told up before it was ever on. Not saved, as the furniture is not.
    pub looked: Option<(f32, f32)>,
    /// The body's height was asked for on this seat.
    pub height_asked: bool,
    /// The furniture last sat on, while still on or getting off it.
    pub used: Option<GlobalFormId>,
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

    /// The furniture the player is on or getting off.
    pub fn in_use(&mut self) -> Option<GlobalFormId> {
        if let Some(seat) = self.seated {
            self.used = Some(seat.seat.furniture);
        } else if self.getting_up.is_none() {
            self.used = None;
        }
        self.used
    }

    /// What the graph raised: `StartAnimatedCamera` gives the view to the
    /// camera bone, `EndAnimatedCamera` takes it back, and so does
    /// `IdleChairGetUp`: the graph stands up, and the bone of a standing
    /// body is behind its head. Off furniture nothing does
    /// (the sprint and the feeding raise the camera's events too).
    pub fn hear<'a>(&mut self, raised: impl Iterator<Item = &'a str>) {
        if !self.busy() {
            (self.animated_camera, self.bone_view) = (false, None);
            (self.first_person, self.head_view) = (false, None);
            self.height_asked = false;
            return;
        }
        for event in raised {
            if event.eq_ignore_ascii_case("StartAnimatedCamera") {
                self.animated_camera = true;
            } else if event.eq_ignore_ascii_case("EndAnimatedCamera")
                || event.eq_ignore_ascii_case(GRAPH_UP)
            {
                (self.animated_camera, self.bone_view) = (false, None);
            }
        }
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
    /// `entering`: the graph has not taken the enter event yet. Told to
    /// then (a station's menu closed while a weapon is put away), there is
    /// nothing to get out of, and it stays where it is.
    pub fn stand_up(&mut self, entering: bool) -> Option<PlayerSeat> {
        let seat = self.seated.take()?;
        self.by_package = None;
        let never_on = self.getting_on.take().is_some() && entering;
        self.getting_up = (!never_on).then_some(seat.marker);
        self.looked = self.looked.filter(|_| never_on && seat.first_person);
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
/// `settled`: the enter was over when the frame began; a key still held
/// from the walk to the chair does not get it up before that.
pub fn wants_up(settled: bool, moving: bool, jump: bool, activate: bool) -> bool {
    settled && (moving || jump || activate)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_ai::furniture::{MarkerUse, Side};

    #[test]
    fn the_keyword_keeps_the_seat_in_first_person() {
        let mut f = bench();
        assert!(!PlayerSeat::of(&f, 0).expect("seat").first_person);
        f.keywords = vec![FORCE_FIRST_PERSON];
        assert!(PlayerSeat::of(&f, 0).expect("seat").first_person);
    }

    #[test]
    fn the_view_is_the_heads_turn_from_rest_and_the_mouse_from_there() {
        let near = |a: Vec3, b: Vec3| assert!((a - b).length() < 1e-5, "{a} {b}");
        // Whatever axes the bone has, at rest it looks ahead and level.
        let rest = Quat::from_rotation_x(0.7) * Quat::from_rotation_z(1.2);
        let (ahead, up) = head_view(rest, rest);
        near(ahead, Vec3::Y);
        near(up, Vec3::Z);
        // Turned to the right and laid on its side.
        let posed = Quat::from_rotation_z(-PI / 2.0) * Quat::from_rotation_y(PI / 2.0) * rest;
        let (ahead, up) = head_view(posed, rest);
        near(ahead, Vec3::X);
        near(up, Vec3::NEG_Y);
        // The mouse turns about the picture's axes, not the world's.
        let (turned, kept) = look_about(ahead, up, PI / 2.0, 0.0);
        near(kept, up);
        near(turned, up.cross(ahead));
        let (raised, tipped) = look_about(ahead, up, 0.0, PI / 2.0);
        near(raised, up);
        near(tipped, -ahead);
    }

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
            perch: false,
            keywords: Vec::new(),
            wait: 0.0,
            list: None,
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
        state.stand_up(false);
        assert_eq!((state.package_seat(), state.by_package), (None, None));
    }

    #[test]
    fn the_cameras_events_count_on_furniture_only_until_the_player_is_up() {
        let start = ["StartAnimatedCamera"];
        let mut state = PlayerFurniture::default();
        state.hear(start.into_iter());
        assert!(!state.animated_camera, "a feeding's, off furniture");
        state.seated = PlayerSeat::of(&bench(), 0);
        state.hear(["FootLeft"].into_iter());
        assert!(!state.animated_camera, "a chair's state raises none");
        state.hear(start.into_iter());
        state.bone_view = Some((Vec3::ZERO, 0.0, 0.0));
        // Getting up, and frames with nothing raised.
        state.stand_up(false);
        state.hear(std::iter::empty());
        assert!(state.animated_camera && state.bone_view.is_some());
        for end in ["EndAnimatedCamera", GRAPH_UP] {
            state.hear([end].into_iter());
            assert_eq!((state.animated_camera, state.bone_view), (false, None));
            state.hear(start.into_iter());
            state.bone_view = Some((Vec3::ZERO, 0.0, 0.0));
        }
        // Up.
        assert!(state.rise(None).is_some());
        state.hear(std::iter::empty());
        assert_eq!((state.animated_camera, state.bone_view), (false, None));
    }

    #[test]
    fn moving_away_or_dying_forgets_the_furniture() {
        let f = bench();
        let seat = PlayerSeat::of(&f, 0).expect("seat");
        let mut state = PlayerFurniture {
            by_package: None,
            sit_request: Some((GlobalFormId(0x600), 30)),
            seated: Some(seat),
            getting_on: Some(GettingOn::new(Vec3::ZERO, 0.0)),
            getting_up: None,
            ..PlayerFurniture::default()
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
    fn the_nearest_allowed_side_is_entered() {
        let both = Marker::new(Vec3::ZERO, 0.0, MarkerUse::Sit, Side::Front)
            .with_sides(Side::Front.bit() | Side::Left.bit());
        let left = both.entry_for(Side::Left);
        assert_eq!(entry_side(&both, left * 2.0), Side::Left);
        let front = both.entry_for(Side::Front);
        assert_eq!(entry_side(&both, front * 2.0), Side::Front);
        // A side the marker does not allow is never chosen.
        let right = both.entry_for(Side::Right);
        assert!(both.allows(entry_side(&both, right * 2.0)));
    }

    #[test]
    fn getting_on_waits_for_the_enter_then_slides_and_follows_the_clip() {
        let from = Vec3::new(100.0, 0.0, 0.0);
        let start = (Vec3::new(60.0, 0.0, 0.0), 3.0);
        let mut g = GettingOn::new(from, -3.0);
        assert!(g.advance((Vec3::ZERO, 0.0), true, false, 1.0));
        assert_eq!(g.at, (from, -3.0), "the weapon is still being put away");
        assert!(g.advance(start, false, true, SLIDE_TIME / 2.0));
        assert!(
            g.at.0.abs_diff_eq(Vec3::new(80.0, 0.0, 0.0), 1e-3),
            "{}",
            g.at.0
        );
        // The short way round, through pi.
        assert!((g.at.1 + PI).abs() < 1e-3, "{}", g.at.1);
        assert!(
            g.advance(start, false, true, SLIDE_TIME),
            "the clip still plays"
        );
        assert_eq!(g.at, start);
        assert!(!g.advance((Vec3::ZERO, 0.0), false, false, 0.01));
        assert_eq!(g.at, (Vec3::ZERO, 0.0));
        // Too far to slide.
        let mut far = GettingOn::new(Vec3::X * 2000.0, 0.0);
        assert!(!far.advance((Vec3::ZERO, 1.0), false, false, 0.01));
        assert_eq!(far.at, (Vec3::ZERO, 1.0));
        // An enter no state ever takes does not hold the player for good.
        let mut stuck = GettingOn::new(from, 0.0);
        let frames = (0..2000).take_while(|_| stuck.advance(start, true, false, 0.1));
        assert!(frames.count() < 200);
    }

    #[test]
    fn standing_up_before_the_graph_got_on_leaves_the_player_where_it_is() {
        let seat = PlayerSeat::of(&bench(), 0).expect("seat");
        for (entering, on, up) in [
            (true, true, false),
            (false, true, true),
            (true, false, true),
        ] {
            let mut state = PlayerFurniture {
                seated: Some(seat),
                getting_on: on.then(|| GettingOn::new(Vec3::X, 0.0)),
                ..PlayerFurniture::default()
            };
            assert_eq!(state.stand_up(entering), Some(seat));
            assert_eq!(state.getting_up.is_some(), up, "{entering} {on}");
            assert_eq!(state.looked, None, "from a chair the view stays");
            assert!(state.getting_on.is_none() && state.seated.is_none());
        }
    }

    #[test]
    fn told_up_before_it_was_on_the_head_gives_the_view_back() {
        let mut f = bench();
        f.keywords = vec![FORCE_FIRST_PERSON];
        for never_on in [true, false] {
            let mut state = PlayerFurniture {
                seated: PlayerSeat::of(&f, 0),
                getting_on: Some(GettingOn::new(Vec3::X, 0.0)),
                looked: Some((1.0, -0.5)),
                ..PlayerFurniture::default()
            };
            state.stand_up(never_on);
            assert_eq!(state.looked, never_on.then_some((1.0, -0.5)));
        }
    }

    #[test]
    fn the_first_person_plays_the_files_of_the_same_name() {
        let third = ["A\\Block.hkx", "A\\male\\Idle.HKX", "A\\Only.hkx"].map(String::from);
        let first = ["B\\idle.hkx", "B\\block.HKX"].map(String::from);
        let clip = |animation, weight, mask| ClipSample {
            animation,
            time: 0.5,
            weight,
            raw_weight: weight,
            mask,
            paced: false,
            mirrored: false,
        };
        let mapped = |clips: &[ClipSample]| {
            let found = first_person_clips(clips, &third, &first)?;
            Some(found.iter().map(|c| c.animation).collect::<Vec<_>>())
        };
        // A part of the body's blend is left out.
        let most = [
            clip(0, 0.7, None),
            clip(2, 0.3, None),
            clip(1, 1.0, Some(0)),
        ];
        assert_eq!(mapped(&most), Some(vec![1]));
        assert_eq!(mapped(&[clip(1, 1.0, None)]), Some(vec![0]));
        // The greater part has no first person clip, or nothing plays.
        assert_eq!(mapped(&[clip(0, 0.3, None), clip(2, 0.7, None)]), None);
        assert_eq!(mapped(&[clip(9, 1.0, None)]), None);
        assert_eq!(mapped(&[clip(0, f32::NAN, None)]), None);
        assert_eq!(mapped(&[]), None);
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
