//! Package procedures as state machines.
//!
//! Each tick a [`Procedure`] looks at where the actor is, the package's
//! location centre and target, the furniture around
//! ([`crate::furniture`]) and how the last move went, and gives an
//! [`Order`]: stand, face somewhere, go somewhere at some gait, or hold a
//! furniture marker's pose. The actor's [`crate::locomotion::Mover`]
//! carries a move out.
//!
//! - Sandbox: go within the radius of the centre if outside it, then
//!   idle ([`SANDBOX_IDLE`] seconds) and do something: sometimes
//!   ([`SANDBOX_USE_CHANCE`]) use a free marker within the radius that
//!   the package allows (furniture: sit and lean markers; idle markers;
//!   not beds) for [`SANDBOX_USE`] seconds (an idle marker: its own
//!   idle time when it has one), else walk to a random navmesh point
//!   within the radius. One that allows sleeping goes to a free bed at
//!   its actor's night ([`crate::time::SleepHours`]) and lies there until
//!   the night is over.
//! - Eat: sit on a free seat near the centre (the eat template's `Sit`),
//!   else sandbox. Eating idles are not played.
//! - Travel: go to the centre (within its radius, at least
//!   [`MIN_TOLERANCE`]), then stand.
//! - Sleep: walk to the free bed nearest the centre (the bed the package
//!   names, as its place or its target, when it names one, wherever it
//!   stands), lie down until the package ends. With no bed: walk to the
//!   centre and sleep standing.
//! - Sit (and UseIdleMarker): the furniture (idle marker) the package
//!   names, with whatever marker it has (a cot's is a bed's), else a free
//!   one near the centre; held until the package ends. With none: go to
//!   the centre and stand.
//! - Patrol: walk the chain of linked references from the patrol start
//!   (the package's place); at an idle marker stand for its idle time
//!   facing its heading. A chain that loops goes round; at the end of
//!   one that does not, a repeatable patrol walks back along it, else the
//!   actor stands at the end. After [`SEAT_TRIES`] failed walks in a row
//!   it stands.
//!
//! An actor that stands on the marker it picks (one placed there, as
//! seated NPCs are in the editor) takes it at once, without walking to
//! its entry; the animator then seats it without the enter clip. The entry
//! it walks to is that of the side it comes from ([`Marker::approach`]).
//! A walk to a marker that fails is tried again after a short wait, up
//! to [`SEAT_TRIES`] in a row. A marker whose entry is off the navmesh
//! (a seat up on a cart) is taken once the actor is within [`USE_REACH`]
//! of its entry in plan view.
//! - Escort: go to the centre at the package's speed, waiting (facing the
//!   target) while the target is farther than the package's waiting
//!   distance until it is [`ESCORT_SLACK`] inside it.
//! - Travel: go to the centre, then stand. One that finds no way (the
//!   navmesh there not loaded) waits [`TRAVEL_RETRY`], longer each time, and asks
//!   again. One whose place is a reference that has moved sets out for it
//!   again once it stands ([`crate::Ai`]).
//! - Flee: run to the centre when the package has one, else away from the
//!   target until [`FLEE_SAFE`] from it.
//! - UseItemAt: go to the target (else the centre) and stand facing it.
//! - Dialogue: walk to within [`TALK_DISTANCE`] of the target and face it.
//! - Wait and procedures not done yet: go to the centre when farther than
//!   its radius, then stand.
//! - Follow: go toward the target when farther than [`FOLLOW_FAR`],
//!   running beyond [`FOLLOW_RUN`], and stop within [`FOLLOW_NEAR`].
//!
//! Unverified (the CK wiki names the procedures and their inputs, not
//! their timings): the idle and use times, the chance to use a marker,
//! the minimum radius ([`MIN_RADIUS`]), the follow, escort, flee and talk
//! distances, the end of a patrol that does not loop, and what a failed
//! move does (sandbox idles briefly and picks another point; a travel and
//! an escort ask again; the others stand).

use glam::{Vec2, Vec3};
use sky_loadorder::GlobalFormId;
use sky_physics::Gait;

use crate::furniture::{Furniture, FurnitureSet, Marker, MarkerUse, Seat};
use crate::locomotion::within;
use crate::navmesh::NavWorld;
use crate::package::ProcedureKind;
use crate::rng::Rng;

/// Seconds a travel that found no way waits before it asks again, twice as
/// long after each failure in a row, [`TRAVEL_SLOWER`] times at most: a way
/// that is searched for and not there costs the whole mesh it is on.
/// TODO(unverified): the original's; no public source gives one.
pub const TRAVEL_RETRY: (f32, f32) = (2.0, 4.0);
/// How many times [`TRAVEL_RETRY`] is doubled.
pub const TRAVEL_SLOWER: u8 = 2;
/// The keyword `FurnitureSpecial` of Skyrim.esm: forges, grindstones,
/// thrones and other places a sandbox must be let use.
pub const FURNITURE_SPECIAL: GlobalFormId = GlobalFormId(0x0006_E9C7);
/// Seconds a sandboxing actor idles between walks.
pub const SANDBOX_IDLE: (f32, f32) = (4.0, 14.0);
/// Seconds before one staggered off its seat looks for one again.
/// TODO(unverified): the port's own.
const STAGGERED: (f32, f32) = (3.0, 4.0);
/// Chance that a sandboxing actor uses a marker rather than walks.
pub const SANDBOX_USE_CHANCE: f32 = 0.5;
/// Seconds a sandboxing actor uses a marker.
pub const SANDBOX_USE: (f32, f32) = (20.0, 60.0);
/// Smallest sandbox/wait radius (game units).
pub const MIN_RADIUS: f32 = 128.0;
/// Smallest arrival tolerance (game units).
pub const MIN_TOLERANCE: f32 = 48.0;
/// How near the centre of a location of radius `radius` counts as there.
pub fn arrival_tolerance(radius: f32) -> f32 {
    radius.clamp(MIN_TOLERANCE, 256.0)
}

/// How near a marker's entry point counts as there.
pub const ENTRY_TOLERANCE: f32 = 24.0;
/// A marker whose entry is off the navmesh (up on a cart's bench, say)
/// is taken from this near its entry in plan view.
pub const USE_REACH: f32 = 64.0;
/// An entry this far above or below the navmesh under it is off it.
pub const ENTRY_STEP: f32 = 48.0;
/// Follow: start moving beyond this distance from the target.
pub const FOLLOW_FAR: f32 = 384.0;
/// Follow: run beyond this distance.
pub const FOLLOW_RUN: f32 = 768.0;
/// Follow: stop within this distance.
pub const FOLLOW_NEAR: f32 = 192.0;
/// Follow with package radii: start moving this far past the minimum.
/// TODO(unverified).
pub const FOLLOW_SLACK: f32 = 32.0;
/// Follow: a target faster than this (units a second) is running, and so
/// is followed at a run. TODO(unverified): the speed; the CK wiki only says
/// a follower of the player sprints when it does.
pub const FOLLOW_TARGET_RUNS: f32 = 200.0;
/// A target faster than this was moved there, not running.
pub const FOLLOW_TARGET_JUMPS: f32 = 1000.0;
/// Escort: wait for a target farther than this, when the package says no
/// "Distance to Wait for Player" ([`Allow::escort_wait`]).
pub const ESCORT_WAIT: f32 = 512.0;
/// Escort: go on once the target is this much inside the waiting distance
/// (half of it when that is less than twice this).
/// TODO(unverified): the original's; no public source gives one.
pub const ESCORT_SLACK: f32 = 64.0;
/// Flee: safe this far from the target.
pub const FLEE_SAFE: f32 = 2048.0;
/// Dialogue: how near the target the actor stands.
pub const TALK_DISTANCE: f32 = 128.0;
/// Patrol: markers remembered for walking back.
pub const PATROL_TRAIL: usize = 64;

/// How the last move went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MoveStatus {
    /// No move under way.
    #[default]
    Idle,
    Moving,
    Arrived,
    Failed,
}

/// What a procedure wants.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Order {
    Stand,
    /// Stand turning to this heading.
    Face(f32),
    Go {
        goal: Vec3,
        gait: Gait,
        tolerance: f32,
        /// The heading kept on the way, in radians: the body walks its
        /// way sideways and backwards (with no sideways speed, backwards
        /// only). None: it faces where it walks.
        face: Option<f32>,
    },
    /// Hold the pose of this furniture marker.
    Use(Seat),
}

/// What the actor is doing, for reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
    Starting,
    Going,
    Idling,
    /// Asleep standing (no bed).
    Sleeping,
    Standing,
    /// Holding a marker's pose.
    Using(MarkerUse),
}

/// Where a procedure is. Public so a save can keep it
/// ([`crate::ActorMemory`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Phase {
    Start,
    Going {
        goal: Vec3,
        gait: Gait,
        tolerance: f32,
        then: Then,
    },
    Idle {
        left: f32,
    },
    Sleeping,
    Standing,
    Facing(f32),
    Using {
        seat: Seat,
        kind: MarkerUse,
        /// Seconds left; None: until the package ends.
        left: Option<f32>,
    },
    /// The actor activated this furniture: a marker of it is taken at the
    /// next tick ([`Procedure::order_furniture`]).
    Ordered(GlobalFormId),
}

/// What follows a move.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Then {
    Idle,
    Sleep,
    Stand,
    Use {
        seat: Seat,
        hold: Option<f32>,
    },
    /// A patrol reached this marker.
    Patrolled(GlobalFormId),
}

/// What the package allows (sandbox inputs, patrol repeat).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Allow {
    /// A sandbox's "Allow Sitting": sit and lean markers of furniture
    /// that is not special.
    pub furniture: bool,
    /// Its "Allow Special Furniture": furniture with the keyword
    /// [`FURNITURE_SPECIAL`] (CK wiki "Sandbox (Procedure)").
    pub special: bool,
    pub idle_markers: bool,
    /// A sandbox's "Allow Sleeping". As a procedure is given it: and it
    /// is its actor's night ([`crate::time::SleepHours`]).
    pub sleeping: bool,
    /// A patrol walks back along a chain that does not loop.
    pub repeat: bool,
    /// A follow's "Min Radius" and "Max Radius" inputs (CK wiki "Follow
    /// (Procedure)": inside the first it stays, beyond the second it
    /// runs).
    pub follow: Option<(u16, u16)>,
    /// An escort's waiting distance, its fourth input (CK wiki "Escort
    /// (Procedure)", `EscortWaitDist`).
    pub escort_wait: Option<u16>,
    /// A hover's "Height" (CK wiki "Hover (Procedure)": the height to
    /// hover at, relative to the location), in whole units.
    pub hover_height: Option<u16>,
    /// A patrol's "Static Pathing?" input: it walks straight from marker
    /// to marker, without the navmesh, and is there in plan view.
    pub static_path: bool,
    /// A patrol's "Start At Nearest?" input (the host places by it; the
    /// walk still starts at the first marker).
    pub nearest_start: bool,
    /// The "Ride Horse if possible?" input: its actor does the package on
    /// its horse ([`crate::Ai::set_horse`]).
    pub ride: bool,
    /// The interrupt flags the procedure overrides while it runs (the
    /// AI does not read them: the host passes them to the runtime's
    /// barks).
    pub interrupts: sky_records::package::InterruptOverride,
}

impl Default for Allow {
    fn default() -> Self {
        Allow {
            furniture: true,
            special: true,
            idle_markers: true,
            sleeping: false,
            repeat: true,
            follow: None,
            escort_wait: None,
            hover_height: None,
            static_path: false,
            nearest_start: false,
            ride: false,
            interrupts: Default::default(),
        }
    }
}

/// References a procedure asks about (linked references of patrol
/// markers, where they are).
pub trait Links {
    /// The reference's linked reference (no keyword).
    fn next(&mut self, reference: GlobalFormId) -> Option<GlobalFormId>;
    fn position(&mut self, reference: GlobalFormId) -> Option<Vec3>;
    /// Whether the reference is in the actor's space: the position of one
    /// elsewhere is no place to walk to. By default it is.
    fn here(&mut self, reference: GlobalFormId) -> bool {
        let _ = reference;
        true
    }
    /// Whether the actor has `keyword`. By default it has none.
    fn has_keyword(&mut self, keyword: GlobalFormId) -> bool {
        let _ = keyword;
        false
    }
    /// Whether the actor may take the furniture `reference`: no one owns
    /// it, or it or a faction of its does. By default it may.
    fn may_use(&mut self, reference: GlobalFormId) -> bool {
        let _ = reference;
        true
    }
}

/// No links (tests, procedures that need none).
pub struct NoLinks;

impl Links for NoLinks {
    fn next(&mut self, _: GlobalFormId) -> Option<GlobalFormId> {
        None
    }
    fn position(&mut self, _: GlobalFormId) -> Option<Vec3> {
        None
    }
}

/// One tick's view of the world.
pub struct ProcInput<'a> {
    pub actor: GlobalFormId,
    pub at: Vec3,
    pub centre: Option<Vec3>,
    pub radius: f32,
    /// How far from the centre furniture is looked for (an "in cell"
    /// location: the whole cell).
    pub area: f32,
    pub target: Option<Vec3>,
    /// The reference the package names as its place or target (a bed, a
    /// chair, a patrol start).
    pub place_ref: Option<GlobalFormId>,
    /// The reference the package names as its target, when it has one (a
    /// bed the package's location, a marker beside it, does not name).
    pub target_ref: Option<GlobalFormId>,
    /// The package's travelling gait.
    pub gait: Gait,
    pub allow: Allow,
    pub status: MoveStatus,
    pub nav: &'a NavWorld,
    pub furniture: &'a mut FurnitureSet,
    pub links: &'a mut dyn Links,
    pub rng: &'a mut Rng,
    pub dt: f32,
}

/// A patrol's way along its chain.
#[derive(Debug, Clone, PartialEq)]
pub struct Patrol {
    /// Markers passed, oldest first (bounded, [`PATROL_TRAIL`]): walked
    /// back when the chain ends.
    pub trail: Vec<GlobalFormId>,
    /// Walking back along it.
    pub back: bool,
}

/// A running procedure. See the module docs.
///
/// Its fields are public so a save can keep where it is
/// ([`crate::ActorMemory`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Procedure {
    pub kind: ProcedureKind,
    pub phase: Phase,
    pub patrol: Option<Patrol>,
    /// The marker it last held (a sandboxing actor moves on to another).
    pub last: Option<Seat>,
    /// Walks that failed in a row (to markers, along a patrol); it stops
    /// trying after [`SEAT_TRIES`]. Of an `Activate`: 1 once it
    /// activated its target.
    pub tries: u8,
    /// A walk to a seat failed: look for one again after the wait.
    pub seek_again: bool,
    /// Where the followed target was at the last tick (not saved).
    pub last_target: Option<Vec3>,
    /// The furniture the package names was not there to be taken when it
    /// was looked for (not saved).
    pub unread: bool,
    /// The furniture it was told to use and is on or on its way to.
    pub ordered: Option<Ordered>,
}

/// Furniture an actor was told to use ([`crate::Ai::use_furniture`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ordered {
    pub furniture: GlobalFormId,
    /// It has sat down on it: its activation, which came before, was not
    /// told a second time ([`crate::Ai::sat_as_ordered`]).
    pub sat: bool,
}

impl Ordered {
    pub fn new(furniture: GlobalFormId) -> Ordered {
        Ordered {
            furniture,
            sat: false,
        }
    }
}

/// How near its target an `Activate` procedure walks.
/// TODO(unverified).
const ACTIVATE_WALK: f32 = 64.0;

/// From how far an actor activates: the distance of its feet to the target
/// over the floor, and the height between them. TODO(unverified): an
/// actor's reach; what stands behind bars farther than this stays shut.
pub const ACTIVATE_REACH: f32 = 180.0;

/// Failed walks to a marker before a procedure does without.
pub const SEAT_TRIES: u8 = 3;

/// The heading from `from` toward `to` (plan view); None when they meet.
fn heading_to(from: Vec3, to: Vec3) -> Option<f32> {
    let d = (to - from).truncate();
    (d.length_squared() > 1.0).then(|| d.y.atan2(d.x))
}

/// The point on the navmesh under `p` (else `p` at the floor of `near`).
fn on_nav(nav: &NavWorld, p: Vec3, near: Vec3) -> Vec3 {
    match nav.locate(p + Vec3::Z * 64.0) {
        Some((_, q)) if q.truncate().distance(p.truncate()) < 48.0 => q,
        _ if (p.z - near.z).abs() < 128.0 => p,
        _ => p.with_z(near.z),
    }
}

/// Whether an entry point lies on the navmesh (within [`ENTRY_STEP`] of
/// its floor): a marker is walked up to from there.
fn entry_is_walkable(nav: &NavWorld, e: Vec3) -> bool {
    nav.locate(e + Vec3::Z * 64.0).is_some_and(|(_, q)| {
        q.truncate().distance(e.truncate()) < 48.0 && (q.z - e.z).abs() <= ENTRY_STEP
    })
}

impl Procedure {
    pub fn new(kind: ProcedureKind) -> Procedure {
        Procedure {
            kind,
            phase: Phase::Start,
            patrol: None,
            last: None,
            tries: 0,
            seek_again: false,
            last_target: None,
            unread: false,
            ordered: None,
        }
    }

    pub fn activity(&self) -> Activity {
        match self.phase {
            // An escort that turns to wait is still on its way.
            Phase::Facing(_) if self.kind == ProcedureKind::Escort => Activity::Going,
            // One that idles between two tries of its way is too.
            Phase::Idle { .. }
                if matches!(self.kind, ProcedureKind::Travel | ProcedureKind::Escort) =>
            {
                Activity::Going
            }
            Phase::Start => Activity::Starting,
            Phase::Going { .. } => Activity::Going,
            Phase::Idle { .. } => Activity::Idling,
            Phase::Sleeping => Activity::Sleeping,
            Phase::Standing | Phase::Facing(_) => Activity::Standing,
            Phase::Using { kind, .. } => Activity::Using(kind),
            Phase::Ordered(_) => Activity::Starting,
        }
    }

    /// Whether the procedure has done what it is for: a travel or an
    /// escort that stands (CK wiki "Escort (Procedure)": it completes when
    /// the escorting actor reaches the destination; one that turns to wait
    /// is still on its way), a patrol that does not repeat at the end of
    /// its chain. None for the procedures whose end is not told apart. A
    /// travel also stands where the way out leads (a door): whether it
    /// arrived is the caller's to say ([`crate::Ai`] looks at where the
    /// actor is).
    ///
    /// TODO(unverified): which procedures the game counts as done.
    pub fn finished(&self, repeat: bool) -> Option<bool> {
        let there = matches!(self.phase, Phase::Standing | Phase::Facing(_));
        match self.kind {
            ProcedureKind::Travel | ProcedureKind::Activate => Some(there),
            ProcedureKind::Escort => Some(self.phase == Phase::Standing),
            ProcedureKind::Patrol if !repeat => Some(self.patrol_over()),
            _ => None,
        }
    }

    /// Whether a patrol stands at the end of its chain.
    pub fn patrol_over(&self) -> bool {
        matches!(self.phase, Phase::Standing | Phase::Facing(_))
            && self.patrol.is_some()
            && self.tries < SEAT_TRIES
    }

    /// The marker held or headed for.
    pub fn seat(&self) -> Option<Seat> {
        match self.phase {
            Phase::Using { seat, .. }
            | Phase::Going {
                then: Then::Use { seat, .. },
                ..
            } => Some(seat),
            _ => None,
        }
    }

    fn go(&mut self, goal: Vec3, gait: Gait, tolerance: f32, then: Then) -> Order {
        self.phase = Phase::Going {
            goal,
            gait,
            tolerance,
            then,
        };
        Order::Go {
            goal,
            gait,
            tolerance,
            face: None,
        }
    }

    fn idle(&mut self, rng: &mut Rng, range: (f32, f32)) -> Order {
        self.phase = Phase::Idle {
            left: rng.range(range.0, range.1),
        };
        Order::Stand
    }

    fn stand(&mut self) -> Order {
        self.phase = Phase::Standing;
        Order::Stand
    }

    fn face(&mut self, yaw: f32) -> Order {
        self.phase = Phase::Facing(yaw);
        Order::Face(yaw)
    }

    /// The actor activated `furniture`: whatever it does, it takes a
    /// marker of it next and holds it as long as the package runs.
    /// TODO(unverified): no public source says when the original gets an
    /// actor up again that its package did not sit down.
    pub fn order_furniture(&mut self, furniture: GlobalFormId) {
        self.phase = Phase::Ordered(furniture);
    }

    /// The furniture's clip left the actor standing (a lever, a pull
    /// chain): one that did not choose the marker itself, or was told to,
    /// is done with it.
    pub fn clip_over(&mut self) -> bool {
        let Phase::Using { seat, .. } = self.phase else {
            return false;
        };
        let told = self.ordered.is_some_and(|o| o.furniture == seat.furniture);
        let done = told || !self.uses_markers() || self.kind == ProcedureKind::Sandbox;
        if done {
            self.phase = Phase::Start;
            self.ordered = None;
        }
        done
    }

    /// Whether the procedure walks to and holds markers of its own.
    fn uses_markers(&self) -> bool {
        matches!(
            self.kind,
            ProcedureKind::Sandbox
                | ProcedureKind::Eat
                | ProcedureKind::Sleep
                | ProcedureKind::Sit
                | ProcedureKind::UseIdleMarker
                | ProcedureKind::Patrol
        )
    }

    /// The order for this tick.
    pub fn update(&mut self, i: &mut ProcInput<'_>) -> Order {
        if let Phase::Ordered(furniture) = self.phase {
            self.phase = Phase::Start;
            // Its own area does not matter: the marker may be anywhere.
            let tries = self.tries;
            let order = self.take_seat(i, i.at, f32::MAX, Some(furniture), None, |_, _| true);
            // An Activate package's actor stays one that has activated.
            if self.kind == ProcedureKind::Activate {
                self.tries = tries;
            }
            // A sandbox gets up as from a marker of its own choosing.
            if self.kind == ProcedureKind::Sandbox {
                let time = Some(i.rng.range(SANDBOX_USE.0, SANDBOX_USE.1));
                match &mut self.phase {
                    Phase::Using { left, .. } => *left = time,
                    Phase::Going {
                        then: Then::Use { hold, .. },
                        ..
                    } => *hold = time,
                    _ => {}
                }
            }
            if let Some(o) = order {
                self.ordered = Some(Ordered::new(furniture));
                return o;
            }
        }
        // Up again, or the way there failed. One that has not looked for
        // its seat yet (another package or branch took over) keeps it.
        if self.phase != Phase::Start
            && self.seat().map(|s| s.furniture) != self.ordered.map(|o| o.furniture)
        {
            self.ordered = None;
        }
        // A follower does not sit on while who it follows walks off.
        let far = i.allow.follow.map_or(FOLLOW_FAR, |(_, max)| f32::from(max));
        if self.kind == ProcedureKind::Follow
            && self.seat().is_some()
            && i.target.is_some_and(|t| t.distance(i.at) > far)
        {
            i.furniture.release(i.actor);
            self.phase = Phase::Start;
        }
        if !self.uses_markers() && self.seat().is_some() {
            let tries = self.tries;
            let order = self.going(i).or_else(|| self.using(i));
            if self.kind == ProcedureKind::Activate {
                self.tries = tries;
            }
            match order {
                Some(o) => return o,
                None => self.phase = Phase::Start,
            }
        }
        match self.kind {
            ProcedureKind::Sandbox => self.sandbox(i),
            ProcedureKind::Eat => self.eat(i),
            ProcedureKind::Follow => self.follow(i),
            ProcedureKind::Travel => self.reach(i, Then::Stand, true),
            ProcedureKind::Sleep => self.sleep(i),
            ProcedureKind::Sit => self.sit(i, &[MarkerUse::Sit, MarkerUse::Lean]),
            ProcedureKind::UseIdleMarker => {
                self.sit(i, &[MarkerUse::Stand, MarkerUse::Lean, MarkerUse::Sit])
            }
            ProcedureKind::Patrol => self.patrol(i),
            ProcedureKind::Escort => self.escort(i),
            ProcedureKind::Flee => self.flee(i),
            ProcedureKind::UseItemAt => self.use_item_at(i),
            ProcedureKind::Dialogue => self.dialogue(i),
            ProcedureKind::Activate => self.activate(i),
            _ => self.reach(i, Then::Stand, false),
        }
    }

    /// The walk under way ended this tick (`i.status`): takes what
    /// follows it now rather than at the next tick, so that between ticks
    /// (when a save is made) nobody is still on its way to where it is.
    /// Gives the order that follows (the next tick asks again). None,
    /// changing nothing, when no walk is under way, or for the procedures
    /// that judge their walks by the distance to what may move (follow,
    /// escort, use item at, and dialogue with someone or flight from
    /// someone with no place to go).
    pub fn end_walk(&mut self, i: &mut ProcInput<'_>) -> Option<Order> {
        let own = match self.kind {
            ProcedureKind::Follow | ProcedureKind::Escort | ProcedureKind::UseItemAt => true,
            ProcedureKind::Activate => i.target.is_some(),
            // With nobody to talk to, it only goes to its place.
            ProcedureKind::Dialogue => i.target.is_some(),
            ProcedureKind::Flee => i.centre.is_none(),
            _ => false,
        };
        if own || !matches!(i.status, MoveStatus::Arrived | MoveStatus::Failed) {
            return None;
        }
        self.going(i)
    }

    /// Going on: the order to keep moving, or what comes after the move.
    fn going(&mut self, i: &mut ProcInput<'_>) -> Option<Order> {
        let Phase::Going {
            goal,
            gait,
            tolerance,
            then,
        } = self.phase
        else {
            return None;
        };
        match i.status {
            MoveStatus::Arrived | MoveStatus::Failed => {
                let failed = i.status == MoveStatus::Failed;
                Some(match then {
                    Then::Idle if failed => self.idle(i.rng, (1.0, 3.0)),
                    Then::Idle => self.idle(i.rng, SANDBOX_IDLE),
                    // A way not there yet: asked again after a while.
                    Then::Stand if failed && self.kind == ProcedureKind::Travel => {
                        let slower = f32::from(1_u8 << self.tries.min(TRAVEL_SLOWER));
                        self.tries = self.tries.saturating_add(1);
                        let (min, max) = TRAVEL_RETRY;
                        self.idle(i.rng, (min * slower, max * slower))
                    }
                    Then::Sleep if !failed => {
                        self.phase = Phase::Sleeping;
                        Order::Stand
                    }
                    Then::Use { seat, hold } if !failed => self.sit_down(i, seat, hold),
                    Then::Use { .. } => {
                        i.furniture.release(i.actor);
                        // Try again after a while.
                        self.tries = self.tries.saturating_add(1);
                        self.seek_again = true;
                        self.idle(i.rng, (1.0, 3.0))
                    }
                    Then::Patrolled(_) if failed => {
                        // Again from the start after a while, a few times.
                        self.tries = self.tries.saturating_add(1);
                        if self.tries >= SEAT_TRIES {
                            self.stand()
                        } else {
                            self.idle(i.rng, (1.0, 3.0))
                        }
                    }
                    Then::Patrolled(marker) => {
                        self.tries = 0;
                        self.patrol_arrived(i, marker)
                    }
                    _ => self.stand(),
                })
            }
            _ => {
                // A marker whose entry is off the navmesh is taken from
                // beside it: the walk there ends short of it.
                if let Then::Use { seat, hold } = then
                    && let Some(entry) = i.furniture.entry(seat)
                {
                    let off = (entry.z - goal.z).abs() > ENTRY_STEP
                        || entry.truncate().distance(goal.truncate()) > ENTRY_TOLERANCE;
                    if off && i.at.truncate().distance(entry.truncate()) <= USE_REACH {
                        return Some(self.sit_down(i, seat, hold));
                    }
                }
                Some(Order::Go {
                    goal,
                    gait,
                    tolerance,
                    face: None,
                })
            }
        }
    }

    /// Knocked off its marker: it looks for one again after a while, not
    /// while it still reels.
    pub(crate) fn reel(&mut self, rng: &mut Rng) {
        self.seek_again = true;
        self.idle(rng, STAGGERED);
    }

    /// At a marker's entry: takes it (or, taken meanwhile, waits and
    /// looks again).
    fn sit_down(&mut self, i: &mut ProcInput<'_>, seat: Seat, hold: Option<f32>) -> Order {
        let kind = i.furniture.marker(seat).map(|m| m.kind);
        match kind {
            Some(kind) if i.furniture.reserve(seat, i.actor) => {
                self.tries = 0;
                self.seek_again = false;
                self.phase = Phase::Using {
                    seat,
                    kind,
                    left: hold,
                };
                Order::Use(seat)
            }
            _ => {
                i.furniture.release(i.actor);
                self.tries = self.tries.saturating_add(1);
                self.seek_again = true;
                self.idle(i.rng, (1.0, 3.0))
            }
        }
    }

    /// Holding a marker: the order, or None once its time is up (the
    /// marker is let go).
    fn using(&mut self, i: &mut ProcInput<'_>) -> Option<Order> {
        let Phase::Using { seat, kind, left } = self.phase else {
            return None;
        };
        if i.furniture.marker(seat).is_none() || i.furniture.user(seat) != Some(i.actor) {
            // Its cell unloaded, or taken: stand.
            i.furniture.release(i.actor);
            return None;
        }
        match left {
            Some(l) if l <= i.dt => {
                i.furniture.release(i.actor);
                self.last = Some(seat);
                None
            }
            Some(l) => {
                self.phase = Phase::Using {
                    seat,
                    kind,
                    left: Some(l - i.dt),
                };
                Some(Order::Use(seat))
            }
            None => Some(Order::Use(seat)),
        }
    }

    /// Heads for the free marker `want` accepts (of `only` when given)
    /// within `radius` of `centre`, reserving it. None when there is none.
    fn take_seat(
        &mut self,
        i: &mut ProcInput<'_>,
        centre: Vec3,
        radius: f32,
        only: Option<GlobalFormId>,
        hold: Option<f32>,
        want: impl Fn(&Furniture, &Marker) -> bool,
    ) -> Option<Order> {
        let mut free = i.furniture.free(i.actor, centre, radius, i.at, only, want);
        free.retain(|&(_, s)| i.furniture.suits(s, |k| i.links.has_keyword(k)));
        // A sandbox chooses no other's bed (CK wiki "Sandbox
        // (Procedure)", which says so of all furniture: chairs and idle
        // markers are not asked yet, #514). One told of passes.
        if only.is_none() && self.kind == ProcedureKind::Sandbox {
            free.retain(|&(_, s)| {
                i.furniture.marker(s).map(|m| m.kind) != Some(MarkerUse::Sleep)
                    || i.links.may_use(s.furniture)
            });
        }
        let seat = if hold.is_some() {
            // A sandboxing actor: any but the one it just left.
            let others: Vec<Seat> = free
                .iter()
                .map(|(_, s)| *s)
                .filter(|s| Some(*s) != self.last)
                .collect();
            if others.is_empty() {
                return None;
            }
            others[i.rng.below(others.len() as u32) as usize]
        } else {
            free.first()?.1
        };
        if !i.furniture.reserve(seat, i.actor) {
            return None;
        }
        let m = *i.furniture.marker(seat)?;
        let hold = match (hold, m.kind) {
            (Some(_), MarkerUse::Stand) => {
                let wait = i.furniture.get(seat.furniture).map_or(0.0, |f| f.wait);
                if wait > 0.0 { Some(wait) } else { hold }
            }
            _ => hold,
        };
        // Already on the marker (placed there, as a seated NPC is in the
        // editor): it takes it where it stands.
        if m.at.truncate().distance(i.at.truncate()) <= ENTRY_TOLERANCE
            && (m.at.z - i.at.z).abs() <= ENTRY_STEP
        {
            return Some(self.sit_down(i, seat, hold));
        }
        // Enter from the side the actor comes from, among those that
        // lead somewhere it can walk (a bed against a wall has one).
        let (side, entry) = m.approach(i.at, |e| entry_is_walkable(i.nav, e));
        i.furniture.set_side(seat, i.actor, side);
        let entry = on_nav(i.nav, entry, i.at);
        Some(self.go(entry, Gait::Walk, ENTRY_TOLERANCE, Then::Use { seat, hold }))
    }

    /// Idling after a failed walk to a marker: stand; once the idle is
    /// over start again (so the marker is looked for again).
    fn retry(&mut self, i: &ProcInput<'_>) -> Option<Order> {
        let Phase::Idle { left } = self.phase else {
            return None;
        };
        if left > i.dt {
            self.phase = Phase::Idle { left: left - i.dt };
            return Some(Order::Stand);
        }
        self.phase = Phase::Start;
        None
    }

    /// Whether to look for a marker now.
    fn seeking(&self) -> bool {
        matches!(self.phase, Phase::Start) && self.tries < SEAT_TRIES
    }

    /// The furniture the package names (as its place, else as its
    /// target) that has a marker `usable` accepts: a package that names a
    /// chair for a sleeper (or a bench for a bed) looks for its own. Only
    /// for the first try: once a walk to it failed (a bed whose entry the
    /// navmesh does not reach), any free marker in the area will do.
    fn named(&self, i: &ProcInput<'_>, usable: impl Fn(&Marker) -> bool) -> Option<GlobalFormId> {
        if self.tries > 0 {
            return None;
        }
        [i.place_ref, i.target_ref].into_iter().flatten().find(|r| {
            i.furniture
                .get(*r)
                .is_some_and(|f| f.markers.iter().any(&usable))
        })
    }

    fn sandbox(&mut self, i: &mut ProcInput<'_>) -> Order {
        if let Some(o) = self.going(i) {
            return o;
        }
        // Its night is over: up from the bed it went to.
        if let Phase::Using {
            kind: MarkerUse::Sleep,
            left: None,
            ..
        } = self.phase
            && !i.allow.sleeping
        {
            i.furniture.release(i.actor);
            self.phase = Phase::Start;
        }
        if let Some(o) = self.using(i) {
            return o;
        }
        if matches!(self.phase, Phase::Using { .. }) {
            return self.idle(i.rng, (1.0, 3.0));
        }
        let centre = i.centre.unwrap_or(i.at);
        let radius = i.radius.max(MIN_RADIUS);
        // Its night: a bed before anything else. After a few walks that
        // failed it does one other thing first.
        let waiting = matches!(self.phase, Phase::Idle { left } if left > i.dt);
        if i.allow.sleeping && !waiting {
            if self.tries >= SEAT_TRIES {
                self.tries = 0;
            } else if let Some(o) = self.go_to_bed(i, centre) {
                return o;
            }
        }
        match self.phase {
            Phase::Start => {
                if i.at.truncate().distance(centre.truncate()) > radius {
                    let goal = i
                        .nav
                        .random_point(centre, radius * 0.5, i.rng)
                        .unwrap_or(centre);
                    self.go(goal, Gait::Walk, MIN_TOLERANCE, Then::Idle)
                } else {
                    self.idle(i.rng, SANDBOX_IDLE)
                }
            }
            Phase::Idle { left } if left > i.dt => {
                self.phase = Phase::Idle { left: left - i.dt };
                Order::Stand
            }
            _ => {
                let allow = i.allow;
                if i.rng.unit() < SANDBOX_USE_CHANCE {
                    let hold = Some(i.rng.range(SANDBOX_USE.0, SANDBOX_USE.1));
                    let want = |f: &Furniture, m: &Marker| {
                        let special = f.keywords.contains(&FURNITURE_SPECIAL);
                        match m.kind {
                            _ if special && !allow.special => false,
                            MarkerUse::Sit | MarkerUse::Lean => special || allow.furniture,
                            MarkerUse::Stand => {
                                let ignored = f.list.as_ref().is_some_and(|l| l.ignored_by_sandbox);
                                allow.idle_markers && !ignored
                            }
                            // Only for the night, above.
                            MarkerUse::Sleep => false,
                        }
                    };
                    if let Some(o) = self.take_seat(i, centre, radius, None, hold, want) {
                        return o;
                    }
                }
                match i.nav.random_point(centre, radius, i.rng) {
                    Some(goal) => self.go(goal, Gait::Walk, 16.0, Then::Idle),
                    None => self.idle(i.rng, SANDBOX_IDLE),
                }
            }
        }
    }

    /// A sandbox's way to a bed of its place (the whole cell for one "in
    /// cell", which says no radius), to lie there until
    /// its night is over (CK wiki "Sandbox (Procedure)"): the nearest
    /// free one, after a walk that failed any. None when there is none.
    fn go_to_bed(&mut self, i: &mut ProcInput<'_>, centre: Vec3) -> Option<Order> {
        let radius = if i.radius > 0.0 {
            i.radius.max(MIN_RADIUS)
        } else {
            i.area.max(MIN_RADIUS)
        };
        let special = i.allow.special;
        // `take_seat` picks at random for a timed use; the time goes.
        let any = (self.tries > 0).then_some(SANDBOX_USE.0);
        let order = self.take_seat(i, centre, radius, None, any, |f, m| {
            m.kind == MarkerUse::Sleep && (special || !f.keywords.contains(&FURNITURE_SPECIAL))
        })?;
        match &mut self.phase {
            Phase::Using { left, .. } => *left = None,
            Phase::Going {
                then: Then::Use { hold, .. },
                ..
            } => *hold = None,
            _ => {}
        }
        Some(order)
    }

    fn eat(&mut self, i: &mut ProcInput<'_>) -> Order {
        // After a failed walk to a seat, the wait over, look again.
        if self.seek_again {
            if let Some(o) = self.retry(i) {
                return o;
            }
            self.seek_again = false;
        }
        if self.seeking()
            && let Some(centre) = i.centre
        {
            let only = self.named(i, |m| m.kind == MarkerUse::Sit);
            let area = i.area;
            if let Some(o) =
                self.take_seat(i, centre, area, only, None, |_, m| m.kind == MarkerUse::Sit)
            {
                return o;
            }
        }
        if let Some(o) = self.going(i) {
            return o;
        }
        if let Some(o) = self.using(i) {
            return o;
        }
        self.sandbox(i)
    }

    fn sleep(&mut self, i: &mut ProcInput<'_>) -> Order {
        if let Some(o) = self.retry(i) {
            return o;
        }
        if self.seeking()
            && let Some(centre) = i.centre
        {
            let only = self.named(i, |m| m.kind == MarkerUse::Sleep);
            let area = i.area;
            if let Some(o) = self.take_seat(i, centre, area, only, None, |_, m| {
                m.kind == MarkerUse::Sleep
            }) {
                return o;
            }
        }
        if let Some(o) = self.going(i) {
            return o;
        }
        if let Some(o) = self.using(i) {
            return o;
        }
        self.reach(i, Then::Sleep, true)
    }

    /// Sit, UseIdleMarker: hold a marker of `uses` until the package ends.
    fn sit(&mut self, i: &mut ProcInput<'_>, uses: &[MarkerUse]) -> Order {
        // A cell's furniture is read on a worker, and may come after the
        // package was chosen (the player's, after a load): then it is
        // looked for again.
        let names = [i.place_ref, i.target_ref];
        let there = names
            .iter()
            .flatten()
            .any(|r| i.furniture.get(*r).is_some());
        if there && std::mem::take(&mut self.unread) {
            self.phase = Phase::Start;
        }
        if let Some(o) = self.retry(i) {
            return o;
        }
        if self.seeking()
            && let Some(centre) = i.centre.or(i.target)
        {
            self.unread = !there && names.iter().any(Option::is_some);
            let area = i.area;
            // A package that names its furniture takes whatever marker it
            // has: a cot's (the Temple's wounded rest on them) is a bed's.
            // TODO(unverified): read from the data (the package names a
            // cot with a Sit procedure), not from a public description.
            let only = self.named(i, |m| uses.contains(&m.kind) || m.kind == MarkerUse::Sleep);
            let named = only.is_some();
            if let Some(o) = self.take_seat(i, centre, area, only, None, |_, m| {
                uses.contains(&m.kind) || (named && m.kind == MarkerUse::Sleep)
            }) {
                return o;
            }
        }
        if let Some(o) = self.going(i) {
            return o;
        }
        if let Some(o) = self.using(i) {
            return o;
        }
        self.reach(i, Then::Stand, false)
    }

    /// Go to the centre (when `always`, or when outside the radius), then
    /// `then`.
    fn reach(&mut self, i: &mut ProcInput<'_>, then: Then, always: bool) -> Order {
        if let Some(o) = self.going(i) {
            return o;
        }
        // Only a travel idles here: between two tries of its way.
        if let Some(o) = self.retry(i) {
            return o;
        }
        match self.phase {
            Phase::Start => {
                let Some(centre) = i.centre else {
                    return self.stand();
                };
                let tolerance = arrival_tolerance(i.radius);
                let far = i.at.truncate().distance(centre.truncate()) > tolerance;
                if always || far {
                    let gait = if then == Then::Sleep {
                        Gait::Walk
                    } else {
                        i.gait
                    };
                    self.go(centre, gait, tolerance, then)
                } else {
                    self.phase = if then == Then::Sleep {
                        Phase::Sleeping
                    } else {
                        Phase::Standing
                    };
                    Order::Stand
                }
            }
            Phase::Facing(y) => Order::Face(y),
            _ => Order::Stand,
        }
    }

    fn patrol(&mut self, i: &mut ProcInput<'_>) -> Order {
        if let Some(o) = self.going(i) {
            return o;
        }
        if let Some(o) = self.retry(i) {
            return o;
        }
        if let Some(o) = self.using(i) {
            return o;
        }
        match self.phase {
            Phase::Start => {
                let start = i.place_ref;
                // A start in another space: to the way there, the load
                // door, as a travel goes (the host takes it through).
                let Some(start) = start.filter(|&s| i.links.here(s)) else {
                    return self.reach(i, Then::Stand, true);
                };
                self.patrol = Some(Patrol {
                    trail: Vec::new(),
                    back: false,
                });
                self.patrol_to(i, start)
            }
            // A marker's idle time is up: on along the chain.
            Phase::Using { seat, .. } => self.patrol_next(i, seat.furniture),
            Phase::Facing(y) => Order::Face(y),
            _ => Order::Stand,
        }
    }

    fn patrol_to(&mut self, i: &mut ProcInput<'_>, marker: GlobalFormId) -> Order {
        let at = i.links.position(marker);
        match at.filter(|_| i.links.here(marker)) {
            Some(at) => {
                let goal = on_nav(i.nav, at, i.at);
                self.go(goal, i.gait, MIN_TOLERANCE, Then::Patrolled(marker))
            }
            // Not found, or through a door: the chain ends here without
            // its end reached.
            None => {
                self.patrol = None;
                self.stand()
            }
        }
    }

    /// At patrol marker `marker`: an idle marker holds the actor for its
    /// idle time, else it goes on.
    fn patrol_arrived(&mut self, i: &mut ProcInput<'_>, marker: GlobalFormId) -> Order {
        let idle = i
            .furniture
            .get(marker)
            .filter(|f| f.wait > 0.0 && f.offers(MarkerUse::Stand))
            .map(|f| f.wait);
        if let Some(wait) = idle {
            let seat = Seat {
                furniture: marker,
                marker: 0,
            };
            if i.furniture.reserve(seat, i.actor) {
                self.phase = Phase::Using {
                    seat,
                    kind: MarkerUse::Stand,
                    left: Some(wait),
                };
                return Order::Use(seat);
            }
        }
        self.patrol_next(i, marker)
    }

    fn patrol_next(&mut self, i: &mut ProcInput<'_>, marker: GlobalFormId) -> Order {
        let repeat = i.allow.repeat;
        let Some(p) = self.patrol.as_mut() else {
            return self.stand();
        };
        let next = if p.back {
            p.trail.pop()
        } else {
            let next = i.links.next(marker);
            if next.is_some() {
                if p.trail.len() >= PATROL_TRAIL {
                    p.trail.remove(0);
                }
                p.trail.push(marker);
            }
            next
        };
        match next {
            Some(n) => self.patrol_to(i, n),
            None if repeat => {
                // The end of the chain (or back at its start): turn round.
                p.back = !p.back;
                let again = if p.back {
                    p.trail.pop()
                } else {
                    i.links.next(marker)
                };
                match again {
                    Some(n) => {
                        if !p.back {
                            p.trail.push(marker);
                        }
                        self.patrol_to(i, n)
                    }
                    None => self.stand(),
                }
            }
            None => {
                let yaw = i.furniture.marker(Seat {
                    furniture: marker,
                    marker: 0,
                });
                match yaw {
                    Some(m) => {
                        let y = m.yaw;
                        self.face(y)
                    }
                    None => self.stand(),
                }
            }
        }
    }

    fn escort(&mut self, i: &mut ProcInput<'_>) -> Order {
        let Some(centre) = i.centre else {
            return self.follow(i);
        };
        let tolerance = i.radius.clamp(MIN_TOLERANCE, 256.0);
        if within(i.at, centre, tolerance) || matches!(self.phase, Phase::Standing) {
            return self.stand();
        }
        if let Some(target) = i.target {
            let d = i.at.truncate().distance(target.truncate());
            let waiting = matches!(self.phase, Phase::Facing(_));
            let wait = i.allow.escort_wait.map_or(ESCORT_WAIT, f32::from);
            let resume = (wait - ESCORT_SLACK).max(wait / 2.0);
            if d > wait || (waiting && d > resume) {
                let yaw = heading_to(i.at, target).unwrap_or(0.0);
                return self.face(yaw);
            }
        }
        if i.status == MoveStatus::Failed && matches!(self.phase, Phase::Going { .. }) {
            return self.idle(i.rng, (1.0, 3.0));
        }
        if let Some(order) = self.retry(i) {
            return order;
        }
        self.go(centre, i.gait, tolerance, Then::Stand)
    }

    fn flee(&mut self, i: &mut ProcInput<'_>) -> Order {
        if i.centre.is_some() {
            if let Some(o) = self.going(i) {
                return o;
            }
            // A walk to furniture it was told to use failed: then on.
            if let Some(o) = self.retry(i) {
                return o;
            }
            if let (Phase::Start, Some(c)) = (self.phase, i.centre) {
                let tolerance = i.radius.clamp(MIN_TOLERANCE, 256.0);
                return self.go(c, Gait::Run, tolerance, Then::Stand);
            }
            return Order::Stand;
        }
        let Some(from) = i.target else {
            return self.stand();
        };
        let d = i.at.truncate().distance(from.truncate());
        if d >= FLEE_SAFE {
            return self.stand();
        }
        let under_way = matches!(self.phase, Phase::Going { .. }) && i.status == MoveStatus::Moving;
        if under_way && let Some(o) = self.going(i) {
            return o;
        }
        let away = (i.at - from).truncate().try_normalize().unwrap_or(Vec2::X);
        let ahead = i.at + (away * (FLEE_SAFE - d + 256.0).min(1024.0)).extend(0.0);
        let goal = i.nav.random_point(ahead, 384.0, i.rng).unwrap_or(ahead);
        self.go(goal, Gait::Run, MIN_TOLERANCE, Then::Stand)
    }

    fn use_item_at(&mut self, i: &mut ProcInput<'_>) -> Order {
        let Some(spot) = i.target.or(i.centre) else {
            return self.stand();
        };
        self.go_and_face(i, spot, 96.0, i.gait)
    }

    fn dialogue(&mut self, i: &mut ProcInput<'_>) -> Order {
        let Some(other) = i.target else {
            return self.reach(i, Then::Stand, false);
        };
        self.go_and_face(i, other, TALK_DISTANCE, Gait::Walk)
    }

    /// Walks up to the target (CK wiki "Activate (Procedure)": to the
    /// object's pivot, a door's too). The activation itself is the
    /// host's, on [`crate::AiEvent::Activate`]. Without a target that can
    /// be told, it goes to its place.
    fn activate(&mut self, i: &mut ProcInput<'_>) -> Order {
        match i.target {
            Some(at) => self.go_and_face(i, at, ACTIVATE_WALK, i.gait),
            None => self.reach(i, Then::Stand, false),
        }
    }

    /// Go within `near` of `spot`, then face it.
    fn go_and_face(&mut self, i: &mut ProcInput<'_>, spot: Vec3, near: f32, gait: Gait) -> Order {
        let d = i.at.truncate().distance(spot.truncate());
        let going = matches!(self.phase, Phase::Going { .. });
        let failed = going && i.status == MoveStatus::Failed;
        if d > near + if going { 0.0 } else { 64.0 } && !failed {
            return self.go(spot, gait, near, Then::Stand);
        }
        match heading_to(i.at, spot) {
            Some(y) => self.face(y),
            None => self.stand(),
        }
    }

    fn follow(&mut self, i: &mut ProcInput<'_>) -> Order {
        let Some(target) = i.target else {
            return self.stand();
        };
        let before = self.last_target.replace(target);
        let runs = before.is_some_and(|b| {
            let speed = b.truncate().distance(target.truncate()) / i.dt;
            i.dt > 0.0 && speed > FOLLOW_TARGET_RUNS && speed < FOLLOW_TARGET_JUMPS
        });
        let (near, far, run) = match i.allow.follow {
            Some((min, max)) => {
                let (min, max) = (f32::from(min), f32::from(max));
                (min, min + FOLLOW_SLACK, max)
            }
            None => (FOLLOW_NEAR, FOLLOW_FAR, FOLLOW_RUN),
        };
        let d = i.at.truncate().distance(target.truncate());
        let moving = matches!(self.phase, Phase::Going { .. });
        if (moving && d > near) || d > far {
            if i.status == MoveStatus::Failed {
                return self.stand();
            }
            let gait = if d > run || runs {
                Gait::Run
            } else {
                Gait::Walk
            };
            self.go(target, gait, near, Then::Stand)
        } else {
            self.stand()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::furniture::Side;
    use crate::navmesh::{Edge, NavMeshData, NavTri};
    use std::collections::HashMap;
    use std::sync::Arc;

    fn gid(n: u32) -> GlobalFormId {
        GlobalFormId::new(0, n)
    }

    /// A 2000 × 2000 floor of two triangles around the origin.
    fn floor() -> NavWorld {
        let mut w = NavWorld::new();
        w.add(Arc::new(NavMeshData {
            room: None,
            id: GlobalFormId::new(0, 1),
            vertices: vec![
                Vec3::new(-1000.0, -1000.0, 0.0),
                Vec3::new(1000.0, -1000.0, 0.0),
                Vec3::new(1000.0, 1000.0, 0.0),
                Vec3::new(-1000.0, 1000.0, 0.0),
            ],
            triangles: vec![
                NavTri {
                    vertices: [0, 1, 2],
                    edges: [Edge::None, Edge::None, Edge::Local(1)],
                    flags: 0,
                },
                NavTri {
                    vertices: [0, 2, 3],
                    edges: [Edge::Local(0), Edge::None, Edge::None],
                    flags: 0,
                },
            ],
            doors: Vec::new(),
        }));
        w
    }

    /// Patrol markers: reference → (position, next).
    #[derive(Default)]
    struct Chain(
        HashMap<GlobalFormId, (Vec3, Option<GlobalFormId>)>,
        /// Furniture of others.
        Vec<GlobalFormId>,
        /// Markers in another space.
        Vec<GlobalFormId>,
    );

    impl Links for Chain {
        fn next(&mut self, r: GlobalFormId) -> Option<GlobalFormId> {
            self.0.get(&r)?.1
        }
        fn position(&mut self, r: GlobalFormId) -> Option<Vec3> {
            Some(self.0.get(&r)?.0)
        }
        fn may_use(&mut self, r: GlobalFormId) -> bool {
            !self.1.contains(&r)
        }
        fn here(&mut self, r: GlobalFormId) -> bool {
            !self.2.contains(&r)
        }
    }

    struct Sim {
        nav: NavWorld,
        furniture: FurnitureSet,
        links: Chain,
        rng: Rng,
        at: Vec3,
        status: MoveStatus,
        goal: Option<(Vec3, f32)>,
        actor: GlobalFormId,
        place_ref: Option<GlobalFormId>,
        target_ref: Option<GlobalFormId>,
        allow: Allow,
        area: f32,
        /// Walks do not move it (it is against something).
        frozen: bool,
        /// Every this many walks fails (0: none do).
        fail_every: u32,
        walks: u32,
    }

    impl Sim {
        fn new(at: Vec3) -> Sim {
            Sim {
                nav: floor(),
                furniture: FurnitureSet::new(),
                links: Chain::default(),
                rng: Rng::new(3),
                at,
                status: MoveStatus::Idle,
                goal: None,
                actor: gid(0x77),
                place_ref: None,
                target_ref: None,
                allow: Allow::default(),
                area: 1024.0,
                frozen: false,
                fail_every: 0,
                walks: 0,
            }
        }

        /// One tick: the procedure's order is carried out by teleporting
        /// 10 units toward the goal (a stand-in mover).
        fn tick(
            &mut self,
            p: &mut Procedure,
            centre: Option<Vec3>,
            radius: f32,
            target: Option<Vec3>,
        ) -> Order {
            let mut i = ProcInput {
                actor: self.actor,
                at: self.at,
                centre,
                radius,
                area: self.area,
                target,
                place_ref: self.place_ref,
                target_ref: self.target_ref,
                gait: Gait::Run,
                allow: self.allow,
                status: self.status,
                nav: &self.nav,
                furniture: &mut self.furniture,
                links: &mut self.links,
                rng: &mut self.rng,
                dt: 0.1,
            };
            let o = p.update(&mut i);
            match o {
                Order::Stand | Order::Face(_) | Order::Use(_) => {
                    self.status = MoveStatus::Idle;
                    self.goal = None;
                }
                Order::Go {
                    goal, tolerance, ..
                } => {
                    if self.goal.is_none_or(|(g, _)| g.distance(goal) > 1.0) {
                        self.walks += 1;
                    }
                    self.goal = Some((goal, tolerance));
                    let to = goal - self.at;
                    if self.fail_every > 0 && self.walks.is_multiple_of(self.fail_every) {
                        self.status = MoveStatus::Failed;
                        self.goal = None;
                    } else if self.frozen {
                        self.status = MoveStatus::Moving;
                    } else if to.truncate().length() <= tolerance {
                        self.status = MoveStatus::Arrived;
                    } else {
                        self.at += to.normalize_or_zero() * to.length().min(10.0);
                        self.status = MoveStatus::Moving;
                    }
                }
            }
            o
        }
    }

    fn chair(id: u32, at: Vec3, kind: MarkerUse) -> Furniture {
        Furniture {
            reference: gid(id),
            markers: vec![Marker::new(at, 0.0, kind, Side::Front)],
            bedroll: false,
            perch: false,
            keywords: Vec::new(),
            wait: 0.0,
            list: None,
        }
    }

    #[test]
    fn sandbox_goes_into_its_area_then_wanders_and_idles_inside_it() {
        let centre = Vec3::new(500.0, 500.0, 0.0);
        let mut sim = Sim::new(Vec3::new(-800.0, -800.0, 0.0));
        let mut p = Procedure::new(ProcedureKind::Sandbox);
        let mut walks = 0;
        let mut idle_ticks = 0;
        let mut entered = None;
        for t in 0..20_000 {
            let o = sim.tick(&mut p, Some(centre), 300.0, None);
            if sim.at.distance(centre) <= 300.0 + 1.0 && entered.is_none() {
                entered = Some(t);
            }
            if entered.is_some() {
                assert!(
                    sim.at.distance(centre) <= 300.0 + 10.0,
                    "left the area at tick {t}"
                );
            }
            match o {
                Order::Stand => idle_ticks += 1,
                Order::Go { gait, .. } => {
                    assert_eq!(gait, Gait::Walk, "sandboxing walks");
                    if p.activity() == Activity::Going && sim.status == MoveStatus::Moving {
                        walks += 1;
                    }
                }
                Order::Face(_) | Order::Use(_) => panic!("no furniture here"),
            }
        }
        assert!(entered.is_some(), "reached the area");
        assert!(
            walks > 100 && idle_ticks > 1000,
            "walks {walks} idles {idle_ticks}"
        );
    }

    /// Ticks a sandbox until it lies on a bed, for at most `n` ticks.
    fn to_bed(sim: &mut Sim, p: &mut Procedure, n: usize) -> bool {
        (0..n).any(|_| {
            sim.tick(p, Some(Vec3::ZERO), 400.0, None);
            p.activity() == Activity::Using(MarkerUse::Sleep)
        })
    }

    #[test]
    fn a_sandbox_at_its_night_goes_to_bed_and_stays_until_it_is_over() {
        let mut sim = Sim::new(Vec3::ZERO);
        sim.furniture.set_cell(
            gid(0x100),
            vec![
                chair(1, Vec3::new(100.0, 0.0, 0.0), MarkerUse::Sit),
                chair(3, Vec3::new(0.0, 300.0, 0.0), MarkerUse::Sleep),
            ],
        );
        let mut p = Procedure::new(ProcedureKind::Sandbox);
        sim.allow.sleeping = true;
        // Straight to it: no idling first, no chair on the way.
        assert!(to_bed(&mut sim, &mut p, 100), "{:?}", p.phase);
        for _ in 0..5_000 {
            sim.tick(&mut p, Some(Vec3::ZERO), 400.0, None);
            assert_eq!(p.activity(), Activity::Using(MarkerUse::Sleep));
        }
        sim.allow.sleeping = false;
        sim.tick(&mut p, Some(Vec3::ZERO), 400.0, None);
        assert_ne!(p.activity(), Activity::Using(MarkerUse::Sleep));
        let bed = Seat {
            furniture: gid(3),
            marker: 0,
        };
        assert_eq!(sim.furniture.user(bed), None, "the bed is let go");
        assert!(!to_bed(&mut sim, &mut p, 5_000), "no bed by day");
    }

    /// An "in cell" sandbox says no radius: its bed is anywhere in the
    /// cell.
    #[test]
    fn a_sandbox_in_cell_sleeps_in_a_bed_across_the_cell() {
        let mut sim = Sim::new(Vec3::ZERO);
        let far = Vec3::new(900.0, 0.0, 0.0);
        sim.furniture
            .set_cell(gid(0x100), vec![chair(3, far, MarkerUse::Sleep)]);
        sim.allow.sleeping = true;
        let mut p = Procedure::new(ProcedureKind::Sandbox);
        let abed = (0..500).any(|_| {
            sim.tick(&mut p, Some(Vec3::ZERO), 0.0, None);
            p.activity() == Activity::Using(MarkerUse::Sleep)
        });
        assert!(abed, "{:?}", p.phase);
    }

    #[test]
    fn a_sandbox_goes_to_no_others_bed() {
        let mut sim = Sim::new(Vec3::ZERO);
        sim.furniture.set_cell(
            gid(0x100),
            vec![
                chair(2, Vec3::new(100.0, 0.0, 0.0), MarkerUse::Sleep),
                chair(3, Vec3::new(0.0, 300.0, 0.0), MarkerUse::Sleep),
            ],
        );
        sim.links.1 = vec![gid(2)];
        sim.allow.sleeping = true;
        let mut p = Procedure::new(ProcedureKind::Sandbox);
        assert!(to_bed(&mut sim, &mut p, 100), "{:?}", p.phase);
        assert_eq!(p.seat().map(|s| s.furniture), Some(gid(3)));
    }

    /// One whose bed cannot be walked to takes another.
    #[test]
    fn a_sandbox_that_cannot_reach_a_bed_tries_another() {
        let mut sim = Sim::new(Vec3::ZERO);
        sim.furniture.set_cell(
            gid(0x100),
            vec![
                chair(2, Vec3::new(100.0, 0.0, 0.0), MarkerUse::Sleep),
                chair(3, Vec3::new(0.0, 300.0, 0.0), MarkerUse::Sleep),
            ],
        );
        sim.allow.sleeping = true;
        sim.fail_every = 1;
        let mut p = Procedure::new(ProcedureKind::Sandbox);
        for _ in 0..50 {
            sim.tick(&mut p, Some(Vec3::ZERO), 400.0, None);
        }
        sim.fail_every = 0;
        assert!(to_bed(&mut sim, &mut p, 2_000), "{:?}", p.phase);
    }

    /// One that can walk to no bed does other things between its tries,
    /// as one with no bed does.
    #[test]
    fn a_sandbox_that_reaches_no_bed_goes_on_as_by_day_between_tries() {
        let mut sim = Sim::new(Vec3::ZERO);
        let bed = chair(2, Vec3::new(0.0, 300.0, 0.0), MarkerUse::Sleep);
        sim.furniture.set_cell(gid(0x100), vec![bed]);
        sim.allow.sleeping = true;
        let mut p = Procedure::new(ProcedureKind::Sandbox);
        let (mut to_bed, mut wanders) = (0, 0);
        for _ in 0..6_000 {
            // No walk to the bed succeeds; every other does.
            let (walks, at) = (sim.walks, sim.at);
            sim.tick(&mut p, Some(Vec3::ZERO), 800.0, None);
            if p.seat().is_some() {
                (sim.at, sim.status) = (at, MoveStatus::Failed);
                to_bed += sim.walks - walks;
            } else {
                wanders += sim.walks - walks;
            }
        }
        assert!(wanders > 5, "{wanders} walks, {to_bed} to the bed");
        assert!(to_bed > 5, "{to_bed}: it goes on trying");
    }

    #[test]
    fn sandbox_uses_free_furniture_and_idle_markers_it_is_allowed() {
        let centre = Vec3::ZERO;
        let mut sim = Sim::new(Vec3::ZERO);
        let mut marker = chair(2, Vec3::new(-100.0, 50.0, 0.0), MarkerUse::Stand);
        marker.wait = 5.0;
        sim.furniture.set_cell(
            gid(0x100),
            vec![
                chair(1, Vec3::new(100.0, 0.0, 0.0), MarkerUse::Sit),
                marker,
                chair(3, Vec3::new(0.0, 100.0, 0.0), MarkerUse::Sleep),
            ],
        );
        let mut p = Procedure::new(ProcedureKind::Sandbox);
        let mut used: HashMap<GlobalFormId, usize> = HashMap::new();
        let mut marker_runs = Vec::new();
        let mut run = 0;
        for _ in 0..40_000 {
            let o = sim.tick(&mut p, Some(centre), 400.0, None);
            if let Order::Use(seat) = o {
                *used.entry(seat.furniture).or_default() += 1;
                run += 1;
                if seat.furniture != gid(2) {
                    continue;
                }
            } else if run > 0 {
                marker_runs.push(run);
                run = 0;
            }
        }
        assert!(used.get(&gid(1)).copied().unwrap_or(0) > 100, "{used:?}");
        assert!(used.get(&gid(2)).copied().unwrap_or(0) > 10, "{used:?}");
        assert!(!used.contains_key(&gid(3)), "no sleeping allowed: {used:?}");
        // The idle marker holds the actor for its idle time (5 s, 50 ticks).
        assert!(
            marker_runs.iter().any(|r| (50..=51).contains(r)),
            "{marker_runs:?}"
        );

        // Not allowed: furniture or idle markers.
        let mut sim2 = Sim::new(Vec3::ZERO);
        sim2.allow = Allow {
            furniture: false,
            idle_markers: false,
            ..Allow::default()
        };
        sim2.furniture = sim.furniture.clone();
        sim2.furniture.release(sim.actor);
        let mut p = Procedure::new(ProcedureKind::Sandbox);
        for _ in 0..10_000 {
            assert!(!matches!(
                sim2.tick(&mut p, Some(centre), 400.0, None),
                Order::Use(_)
            ));
        }
    }

    /// The default processing of an activation: any procedure takes a
    /// marker of the furniture and stays on it.
    #[test]
    fn an_ordered_piece_of_furniture_is_walked_to_and_held() {
        for kind in [
            ProcedureKind::Activate,
            ProcedureKind::Travel,
            ProcedureKind::Sandbox,
            ProcedureKind::Sit,
        ] {
            let mut sim = Sim::new(Vec3::ZERO);
            sim.furniture.set_cell(
                gid(0x100),
                vec![
                    chair(1, Vec3::new(40.0, 0.0, 0.0), MarkerUse::Sit),
                    chair(2, Vec3::new(600.0, 0.0, 0.0), MarkerUse::Sit),
                ],
            );
            let mut p = Procedure::new(kind.clone());
            p.order_furniture(gid(2));
            let mut on = 0;
            for _ in 0..3000 {
                let o = sim.tick(&mut p, Some(Vec3::ZERO), 100.0, Some(Vec3::ZERO));
                match o {
                    Order::Use(s) if s.furniture == gid(2) => {
                        assert_eq!(p.ordered.map(|o| o.furniture), Some(gid(2)));
                        on += 1;
                    }
                    // A sandbox's time there is up after a while.
                    _ if kind == ProcedureKind::Sandbox => {}
                    _ => assert_eq!(on, 0, "{kind:?} got up: {o:?}"),
                }
            }
            assert!(on > 100, "{kind:?}: {on}");
            // Its clip over, one that was told the marker leaves it (a
            // sandbox got up by itself above).
            if kind != ProcedureKind::Sandbox {
                assert!(p.clip_over());
                assert!(!matches!(
                    sim.tick(&mut p, Some(Vec3::ZERO), 100.0, None),
                    Order::Use(_)
                ));
                assert_eq!(p.ordered, None, "the next time is its own");
            }
        }
    }

    /// A patrol that a script has pull a lever goes on with its patrol.
    #[test]
    fn a_patrol_leaves_the_lever_it_was_told_to_pull() {
        let mut sim = Sim::new(Vec3::ZERO);
        sim.furniture
            .set_cell(gid(0x100), vec![chair(2, Vec3::ZERO, MarkerUse::Stand)]);
        let ends = [Vec3::new(300.0, 0.0, 0.0), Vec3::new(600.0, 0.0, 0.0)];
        sim.links.0.insert(gid(10), (ends[0], Some(gid(11))));
        sim.links.0.insert(gid(11), (ends[1], Some(gid(10))));
        sim.place_ref = Some(gid(10));
        let mut p = Procedure::new(ProcedureKind::Patrol);
        p.order_furniture(gid(2));
        assert!(matches!(sim.tick(&mut p, None, 0.0, None), Order::Use(_)));
        assert!(p.clip_over());
        assert!(matches!(
            sim.tick(&mut p, None, 0.0, None),
            Order::Go { .. }
        ));
    }

    /// A start behind a load door: the walk goes to the way there (the
    /// centre the host gives), and no chain is begun or ended.
    #[test]
    fn a_patrol_starting_in_another_space_walks_to_the_way_there() {
        let mut sim = Sim::new(Vec3::ZERO);
        sim.links
            .0
            .insert(gid(10), (Vec3::new(5000.0, 0.0, 0.0), None));
        sim.links.2.push(gid(10));
        sim.place_ref = Some(gid(10));
        let mut p = Procedure::new(ProcedureKind::Patrol);
        let door = Vec3::new(300.0, 0.0, 0.0);
        let o = sim.tick(&mut p, Some(door), 0.0, None);
        assert!(
            matches!(o, Order::Go { goal, .. } if goal.distance(door) < 1.0),
            "{o:?}"
        );
        assert!(p.patrol.is_none() && !p.patrol_over());
    }

    /// One fleeing to a place whose walk to ordered furniture fails runs
    /// on to its place.
    #[test]
    fn a_flight_goes_on_after_a_failed_walk_to_ordered_furniture() {
        let mut sim = Sim::new(Vec3::ZERO);
        let chairs = vec![chair(2, Vec3::new(0.0, 600.0, 0.0), MarkerUse::Sit)];
        sim.furniture.set_cell(gid(0x100), chairs);
        let safe = Vec3::new(900.0, 0.0, 0.0);
        let mut p = Procedure::new(ProcedureKind::Flee);
        p.order_furniture(gid(2));
        sim.fail_every = 1;
        for _ in 0..5 {
            sim.tick(&mut p, Some(safe), 100.0, None);
        }
        sim.fail_every = 0;
        for _ in 0..2000 {
            sim.tick(&mut p, Some(safe), 100.0, None);
        }
        assert!(sim.at.distance(safe) <= 100.0, "{} {:?}", sim.at, p.phase);
    }

    /// The one followed walks off: the follower gets up and goes after.
    #[test]
    fn a_follower_gets_up_from_ordered_furniture_to_follow() {
        let mut sim = Sim::new(Vec3::ZERO);
        sim.furniture
            .set_cell(gid(0x100), vec![chair(2, Vec3::ZERO, MarkerUse::Sit)]);
        let mut p = Procedure::new(ProcedureKind::Follow);
        p.order_furniture(gid(2));
        let near = sim.tick(&mut p, None, 0.0, Some(Vec3::new(100.0, 0.0, 0.0)));
        assert!(matches!(near, Order::Use(_)), "{near:?}");
        let off = sim.tick(&mut p, None, 0.0, Some(Vec3::new(900.0, 0.0, 0.0)));
        assert!(matches!(off, Order::Go { .. }), "{off:?}");
    }

    /// Taken: nobody is seated, and the procedure goes on as before.
    #[test]
    fn ordered_furniture_that_is_taken_is_left_alone() {
        let mut sim = Sim::new(Vec3::ZERO);
        sim.furniture.set_cell(
            gid(0x100),
            vec![chair(2, Vec3::new(600.0, 0.0, 0.0), MarkerUse::Sit)],
        );
        let seat = Seat {
            furniture: gid(2),
            marker: 0,
        };
        assert!(sim.furniture.reserve(seat, gid(0x88)));
        let mut p = Procedure::new(ProcedureKind::Travel);
        p.order_furniture(gid(2));
        for _ in 0..200 {
            let o = sim.tick(&mut p, Some(Vec3::ZERO), 100.0, None);
            assert!(!matches!(o, Order::Use(_)), "{o:?}");
        }
        assert_eq!(sim.furniture.user(seat), Some(gid(0x88)));
    }

    /// "Allow Sitting" is for the plain seats, "Allow Special Furniture"
    /// for the forges and thrones.
    #[test]
    fn a_sandbox_uses_special_furniture_only_when_let() {
        for (furniture, special) in [(true, false), (false, true), (false, false)] {
            let mut sim = Sim::new(Vec3::ZERO);
            let mut forge = chair(2, Vec3::new(-100.0, 0.0, 0.0), MarkerUse::Sit);
            forge.keywords = vec![FURNITURE_SPECIAL];
            sim.furniture.set_cell(
                gid(0x100),
                vec![chair(1, Vec3::new(100.0, 0.0, 0.0), MarkerUse::Sit), forge],
            );
            sim.allow = Allow {
                furniture,
                special,
                ..Allow::default()
            };
            let mut p = Procedure::new(ProcedureKind::Sandbox);
            let mut used = [false; 2];
            for _ in 0..40_000 {
                if let Order::Use(s) = sim.tick(&mut p, Some(Vec3::ZERO), 400.0, None) {
                    used[usize::from(s.furniture == gid(2))] = true;
                }
            }
            assert_eq!(used, [furniture, special]);
        }
    }

    #[test]
    fn travel_goes_then_stands_and_sleep_sleeps() {
        let bed = Vec3::new(600.0, 0.0, 0.0);
        let mut sim = Sim::new(Vec3::ZERO);
        let mut p = Procedure::new(ProcedureKind::Travel);
        let o = sim.tick(&mut p, Some(bed), 64.0, None);
        assert!(
            matches!(
                o,
                Order::Go {
                    gait: Gait::Run,
                    ..
                }
            ),
            "travel uses the package gait"
        );
        for _ in 0..200 {
            sim.tick(&mut p, Some(bed), 64.0, None);
        }
        assert_eq!(p.activity(), Activity::Standing);
        assert!(sim.at.distance(bed) <= 64.0);

        let mut sim = Sim::new(Vec3::ZERO);
        let mut p = Procedure::new(ProcedureKind::Sleep);
        let o = sim.tick(&mut p, Some(bed), 0.0, None);
        assert!(
            matches!(
                o,
                Order::Go {
                    gait: Gait::Walk,
                    ..
                }
            ),
            "to bed at a walk"
        );
        for _ in 0..200 {
            sim.tick(&mut p, Some(bed), 0.0, None);
        }
        assert_eq!(p.activity(), Activity::Sleeping);
    }

    /// A sleep package whose place is a marker beside the bed names the bed
    /// as its target: it lies there, though the bed is out of the
    /// package's radius (Gerda's bed is 380 units from her place).
    #[test]
    fn sleep_uses_the_bed_named_as_target_wherever_it_stands() {
        let bed = Vec3::new(-700.0, 0.0, 0.0);
        let centre = Vec3::new(300.0, 0.0, 0.0);
        let seat = Seat {
            furniture: gid(2),
            marker: 0,
        };
        let mut sim = Sim::new(centre);
        sim.area = 256.0;
        sim.furniture.set_cell(
            gid(0x100),
            vec![
                chair(2, bed, MarkerUse::Sleep),
                chair(3, centre, MarkerUse::Sleep),
            ],
        );
        // The place is not furniture; the target is the far bed.
        sim.place_ref = Some(gid(99));
        sim.target_ref = Some(gid(2));
        let mut p = Procedure::new(ProcedureKind::Sleep);
        let mut o = Order::Stand;
        for _ in 0..400 {
            o = sim.tick(&mut p, Some(centre), 0.0, None);
        }
        assert_eq!(o, Order::Use(seat));
        // Without the name it takes the one in its area, not that far one.
        let mut sim = Sim::new(centre);
        sim.area = 256.0;
        sim.furniture.set_cell(
            gid(0x100),
            vec![
                chair(2, bed, MarkerUse::Sleep),
                chair(3, centre, MarkerUse::Sleep),
            ],
        );
        let mut p = Procedure::new(ProcedureKind::Sleep);
        for _ in 0..400 {
            o = sim.tick(&mut p, Some(centre), 0.0, None);
        }
        assert!(matches!(o, Order::Use(s) if s.furniture == gid(3)), "{o:?}");
    }

    /// A sleep package that names furniture with no bed marker (a chair)
    /// looks for a bed as if it named nothing.
    #[test]
    fn a_package_naming_furniture_it_cannot_use_looks_for_its_own() {
        let mut sim = Sim::new(Vec3::ZERO);
        sim.furniture.set_cell(
            gid(0x100),
            vec![
                chair(1, Vec3::new(100.0, 0.0, 0.0), MarkerUse::Sit),
                chair(2, Vec3::new(300.0, 0.0, 0.0), MarkerUse::Sleep),
            ],
        );
        sim.target_ref = Some(gid(1));
        let mut p = Procedure::new(ProcedureKind::Sleep);
        let mut o = Order::Stand;
        for _ in 0..400 {
            o = sim.tick(&mut p, Some(Vec3::new(200.0, 0.0, 0.0)), 0.0, None);
        }
        assert!(matches!(o, Order::Use(s) if s.furniture == gid(2)), "{o:?}");
    }

    /// The walk to the bed a package names fails (its entry is out of the
    /// navmesh's reach): the next try takes any free bed in the area, as
    /// Sigurd does with his upstairs bed.
    #[test]
    fn after_a_failed_walk_to_the_named_bed_any_bed_will_do() {
        let centre = Vec3::new(200.0, 0.0, 0.0);
        let mut sim = Sim::new(Vec3::ZERO);
        sim.furniture.set_cell(
            gid(0x100),
            vec![
                chair(2, Vec3::new(-700.0, 0.0, 0.0), MarkerUse::Sleep),
                chair(3, Vec3::new(300.0, 0.0, 0.0), MarkerUse::Sleep),
            ],
        );
        sim.target_ref = Some(gid(2));
        // The first walk fails, the next ones do not.
        sim.fail_every = 2;
        sim.walks = 1;
        let mut p = Procedure::new(ProcedureKind::Sleep);
        let mut first = None;
        let mut o = Order::Stand;
        for _ in 0..600 {
            o = sim.tick(&mut p, Some(centre), 1000.0, None);
            if first.is_none()
                && let Some(Seat { furniture, .. }) = p.seat()
            {
                first = Some(furniture);
            }
        }
        assert_eq!(first, Some(gid(2)), "the named bed first");
        assert!(matches!(o, Order::Use(s) if s.furniture == gid(3)), "{o:?}");
    }

    /// The Temple's wounded: a Sit package naming a cot lies on it; one
    /// that names nothing does not sit on a bed.
    #[test]
    fn a_sit_package_naming_a_cot_lies_on_it() {
        let cot = Vec3::new(200.0, 0.0, 0.0);
        let mut sim = Sim::new(Vec3::ZERO);
        sim.furniture
            .set_cell(gid(0x100), vec![chair(7, cot, MarkerUse::Sleep)]);
        sim.place_ref = Some(gid(7));
        let mut p = Procedure::new(ProcedureKind::Sit);
        let mut o = Order::Stand;
        for _ in 0..200 {
            o = sim.tick(&mut p, Some(cot), 100.0, None);
        }
        assert!(matches!(o, Order::Use(s) if s.furniture == gid(7)), "{o:?}");
        assert_eq!(p.activity(), Activity::Using(MarkerUse::Sleep));
        let mut sim = Sim::new(Vec3::ZERO);
        sim.furniture
            .set_cell(gid(0x100), vec![chair(7, cot, MarkerUse::Sleep)]);
        let mut p = Procedure::new(ProcedureKind::Sit);
        for _ in 0..200 {
            o = sim.tick(&mut p, Some(cot), 100.0, None);
        }
        assert!(!matches!(o, Order::Use(_)), "{o:?}");
    }

    #[test]
    fn sleep_lies_in_the_named_bed_or_the_nearest_free_one() {
        let mut sim = Sim::new(Vec3::ZERO);
        let near = Vec3::new(300.0, 0.0, 0.0);
        let named = Vec3::new(-400.0, 0.0, 0.0);
        sim.furniture.set_cell(
            gid(0x100),
            vec![
                chair(1, near, MarkerUse::Sleep),
                chair(2, named, MarkerUse::Sleep),
                chair(3, Vec3::new(10.0, 0.0, 0.0), MarkerUse::Sit),
            ],
        );
        // The package names bed 2.
        sim.place_ref = Some(gid(2));
        let mut p = Procedure::new(ProcedureKind::Sleep);
        let mut o = Order::Stand;
        for _ in 0..200 {
            o = sim.tick(&mut p, Some(named), 0.0, None);
        }
        let seat = Seat {
            furniture: gid(2),
            marker: 0,
        };
        assert_eq!(o, Order::Use(seat));
        assert_eq!(p.activity(), Activity::Using(MarkerUse::Sleep));
        assert_eq!(sim.furniture.user(seat), Some(sim.actor));

        // Another sleeper near both, its package naming no bed: bed 2 is
        // taken, so bed 1.
        let mut other = Sim::new(Vec3::new(-300.0, 0.0, 0.0));
        other.actor = gid(0x78);
        other.furniture = sim.furniture.clone();
        let mut p = Procedure::new(ProcedureKind::Sleep);
        for _ in 0..200 {
            o = other.tick(&mut p, Some(Vec3::ZERO), 0.0, None);
        }
        assert_eq!(
            o,
            Order::Use(Seat {
                furniture: gid(1),
                marker: 0
            })
        );
    }

    #[test]
    fn sit_and_eat_take_a_seat_and_hold_it() {
        let mut sim = Sim::new(Vec3::ZERO);
        sim.furniture.set_cell(
            gid(0x100),
            vec![chair(1, Vec3::new(200.0, 100.0, 0.0), MarkerUse::Sit)],
        );
        for kind in [ProcedureKind::Sit, ProcedureKind::Eat] {
            sim.at = Vec3::ZERO;
            sim.furniture.release(sim.actor);
            let mut p = Procedure::new(kind.clone());
            let mut o = Order::Stand;
            for _ in 0..500 {
                o = sim.tick(&mut p, Some(Vec3::ZERO), 300.0, None);
            }
            assert!(matches!(o, Order::Use(_)), "{kind:?}: {o:?}");
            assert_eq!(p.activity(), Activity::Using(MarkerUse::Sit));
            assert!(p.seat().is_some());
        }
        // No seat: sit stands at its place, eat sandboxes.
        let mut sim = Sim::new(Vec3::ZERO);
        let mut p = Procedure::new(ProcedureKind::Sit);
        for _ in 0..100 {
            assert!(!matches!(
                sim.tick(&mut p, Some(Vec3::ZERO), 0.0, None),
                Order::Use(_)
            ));
        }
        assert_eq!(p.activity(), Activity::Standing);
    }

    /// A seat up on a cart's bench: its entry is off the navmesh, and
    /// the actor walking to it is stopped by the cart short of it. Close
    /// to it in plan view, it takes the seat.
    #[test]
    fn a_seat_up_off_the_navmesh_is_taken_from_beside_it() {
        let mut sim = Sim::new(Vec3::new(0.0, 0.0, 0.0));
        let mut bench = chair(1, Vec3::new(112.0, 0.0, 138.0), MarkerUse::Sit);
        bench.markers[0].entry = Vec3::new(48.0, 0.0, 138.0);
        sim.furniture.set_cell(gid(0x100), vec![bench]);
        sim.frozen = true;
        let mut p = Procedure::new(ProcedureKind::Sit);
        let mut o = Order::Stand;
        for _ in 0..20 {
            o = sim.tick(&mut p, Some(Vec3::new(112.0, 0.0, 138.0)), 0.0, None);
        }
        assert!(matches!(o, Order::Use(_)), "{o:?}");
        // Far from it (in plan view), it walks on.
        let mut sim = Sim::new(Vec3::new(-600.0, 0.0, 0.0));
        let mut bench = chair(1, Vec3::new(112.0, 0.0, 138.0), MarkerUse::Sit);
        bench.markers[0].entry = Vec3::new(48.0, 0.0, 138.0);
        sim.furniture.set_cell(gid(0x100), vec![bench]);
        sim.frozen = true;
        let mut p = Procedure::new(ProcedureKind::Sit);
        for _ in 0..20 {
            let o = sim.tick(&mut p, Some(Vec3::new(112.0, 0.0, 138.0)), 0.0, None);
            assert!(matches!(o, Order::Go { .. }), "{o:?}");
        }
    }

    /// A bed against the east wall of the floor (its front side is
    /// outside the navmesh): the actor takes the side that is on it, and
    /// the walk goes there, with the side kept for the pose.
    #[test]
    fn a_bed_is_entered_from_the_side_that_can_be_walked_to() {
        let at = Vec3::new(950.0, 0.0, 0.0);
        let bed = |bits: u16| Furniture {
            reference: gid(1),
            markers: vec![Marker::new(at, 0.0, MarkerUse::Sleep, Side::Front).with_sides(bits)],
            bedroll: false,
            perch: false,
            keywords: Vec::new(),
            wait: 0.0,
            list: None,
        };
        // Facing +x: the front is at x = 1014 (off the floor), the back at 886.
        let go = |bits: u16, from: Vec3| {
            let mut sim = Sim::new(from);
            sim.furniture.set_cell(gid(0x100), vec![bed(bits)]);
            let mut p = Procedure::new(ProcedureKind::Sleep);
            let o = sim.tick(&mut p, Some(at), 0.0, None);
            let seat = Seat {
                furniture: gid(1),
                marker: 0,
            };
            (o, sim.furniture.side(seat))
        };
        let (o, side) = go(Side::Front.bit() | Side::Behind.bit(), Vec3::ZERO);
        assert_eq!(side, Some(Side::Behind));
        assert!(
            matches!(o, Order::Go { goal, .. } if goal.truncate().distance(Vec2::new(886.0, 0.0)) < 1.0),
            "{o:?}"
        );
        // With only the front, it has no better and goes there.
        let (_, side) = go(Side::Front.bit(), Vec3::ZERO);
        assert_eq!(side, Some(Side::Front));
        // On the floor on both sides, the nearer one: from the west the
        // behind side (886), from beyond the east wall the front.
        let at2 = Vec3::new(0.0, 0.0, 0.0);
        let mid = |from: Vec3| {
            let mut sim = Sim::new(from);
            let mut b = bed(Side::Front.bit() | Side::Behind.bit());
            b.markers[0] = Marker::new(at2, 0.0, MarkerUse::Sleep, Side::Front)
                .with_sides(Side::Front.bit() | Side::Behind.bit());
            sim.furniture.set_cell(gid(0x100), vec![b]);
            let mut p = Procedure::new(ProcedureKind::Sleep);
            sim.tick(&mut p, Some(at2), 0.0, None);
            sim.furniture.side(Seat {
                furniture: gid(1),
                marker: 0,
            })
        };
        assert_eq!(mid(Vec3::new(500.0, 0.0, 0.0)), Some(Side::Front));
        assert_eq!(mid(Vec3::new(-500.0, 0.0, 0.0)), Some(Side::Behind));
    }

    /// An actor placed on its chair (as seated NPCs are in the editor)
    /// sits there at once; one beside it walks to the entry first.
    #[test]
    fn an_actor_on_its_marker_takes_it_where_it_stands() {
        let at = Vec3::new(300.0, 0.0, 0.0);
        let mut sim = Sim::new(at + Vec3::new(4.0, 3.0, 0.0));
        sim.furniture
            .set_cell(gid(0x100), vec![chair(1, at, MarkerUse::Sit)]);
        sim.frozen = true;
        let mut p = Procedure::new(ProcedureKind::Sit);
        let o = sim.tick(&mut p, Some(at), 0.0, None);
        assert!(matches!(o, Order::Use(_)), "{o:?}");
        let mut sim = Sim::new(at + Vec3::new(0.0, 200.0, 0.0));
        sim.furniture
            .set_cell(gid(0x100), vec![chair(1, at, MarkerUse::Sit)]);
        let mut p = Procedure::new(ProcedureKind::Sit);
        let o = sim.tick(&mut p, Some(at), 0.0, None);
        assert!(matches!(o, Order::Go { .. }), "{o:?}");
    }

    #[test]
    fn a_seat_read_after_the_package_was_chosen_is_still_taken() {
        let at = Vec3::new(300.0, 0.0, 0.0);
        let mut sim = Sim::new(at + Vec3::new(0.0, 40.0, 0.0));
        sim.frozen = true;
        sim.place_ref = Some(gid(1));
        let mut p = Procedure::new(ProcedureKind::Sit);
        for _ in 0..3 {
            let o = sim.tick(&mut p, Some(at), 0.0, None);
            assert!(!matches!(o, Order::Use(_)), "{o:?}");
        }
        sim.furniture
            .set_cell(gid(0x100), vec![chair(1, at, MarkerUse::Sit)]);
        let o = sim.tick(&mut p, Some(at), 0.0, None);
        assert!(matches!(o, Order::Go { .. } | Order::Use(_)), "{o:?}");
        assert!(sim.furniture.seat_of(gid(0x77)).is_some(), "{o:?}");
    }

    /// A walk that fails now and then (crowds, doors) does not end a
    /// patrol: only failures in a row do.
    #[test]
    fn a_patrol_keeps_going_past_occasional_failures() {
        let mut sim = Sim::new(Vec3::ZERO);
        let pts = [
            Vec3::new(200.0, 0.0, 0.0),
            Vec3::new(400.0, 0.0, 0.0),
            Vec3::new(400.0, 300.0, 0.0),
        ];
        sim.links.0.insert(gid(10), (pts[0], Some(gid(11))));
        sim.links.0.insert(gid(11), (pts[1], Some(gid(12))));
        sim.links.0.insert(gid(12), (pts[2], Some(gid(10))));
        sim.place_ref = Some(gid(10));
        sim.fail_every = 10;
        let mut p = Procedure::new(ProcedureKind::Patrol);
        for _ in 0..30_000 {
            sim.tick(&mut p, None, 0.0, None);
        }
        assert!(sim.walks > 100, "{} walks", sim.walks);
        assert_ne!(p.activity(), Activity::Standing);
    }

    /// Eat looks for a seat again after a walk to one failed.
    #[test]
    fn eat_tries_a_seat_again_after_a_failed_walk() {
        let mut sim = Sim::new(Vec3::ZERO);
        sim.furniture.set_cell(
            gid(0x100),
            vec![chair(1, Vec3::new(200.0, 100.0, 0.0), MarkerUse::Sit)],
        );
        sim.fail_every = 1;
        let mut p = Procedure::new(ProcedureKind::Eat);
        for _ in 0..5 {
            sim.tick(&mut p, Some(Vec3::ZERO), 300.0, None);
        }
        sim.fail_every = 0;
        let mut o = Order::Stand;
        for _ in 0..2000 {
            o = sim.tick(&mut p, Some(Vec3::ZERO), 300.0, None);
            if matches!(o, Order::Use(_)) {
                break;
            }
        }
        assert!(matches!(o, Order::Use(_)), "{o:?}");
        // And holds it while the package runs (not a sandbox's while).
        for _ in 0..1000 {
            o = sim.tick(&mut p, Some(Vec3::ZERO), 300.0, None);
        }
        assert!(matches!(o, Order::Use(_)), "{o:?}");
    }

    #[test]
    fn patrol_walks_its_chain_waits_at_idle_markers_and_turns_round() {
        let mut sim = Sim::new(Vec3::ZERO);
        let pts = [
            Vec3::new(200.0, 0.0, 0.0),
            Vec3::new(400.0, 0.0, 0.0),
            Vec3::new(400.0, 300.0, 0.0),
        ];
        // 10 → 11 → 12, no loop; 11 is an idle marker with 2 s.
        sim.links.0.insert(gid(10), (pts[0], Some(gid(11))));
        sim.links.0.insert(gid(11), (pts[1], Some(gid(12))));
        sim.links.0.insert(gid(12), (pts[2], None));
        let mut marker = Furniture::idle_marker(gid(11), pts[1], [0.0; 3], 2.0);
        marker.wait = 2.0;
        sim.furniture.set_cell(gid(0x100), vec![marker]);
        sim.place_ref = Some(gid(10));
        let mut p = Procedure::new(ProcedureKind::Patrol);
        let mut visits = Vec::new();
        let mut waited = 0;
        for _ in 0..3000 {
            let o = sim.tick(&mut p, Some(pts[0]), 0.0, None);
            if let Order::Use(_) = o {
                waited += 1;
            }
            for (k, pt) in pts.iter().enumerate() {
                if sim.at.distance(*pt) < MIN_TOLERANCE && visits.last() != Some(&k) {
                    visits.push(k);
                }
            }
        }
        // There and back again, more than once.
        assert!(
            visits.windows(5).any(|w| w == [0, 1, 2, 1, 0]),
            "{visits:?}"
        );
        assert!(waited >= 20, "waited {waited}");

        // Not repeatable: stands at the end.
        let mut sim2 = Sim::new(Vec3::ZERO);
        sim2.links = Chain(sim.links.0.clone(), Vec::new(), Vec::new());
        sim2.place_ref = Some(gid(10));
        sim2.allow.repeat = false;
        let mut p = Procedure::new(ProcedureKind::Patrol);
        for _ in 0..3000 {
            sim2.tick(&mut p, Some(pts[0]), 0.0, None);
        }
        assert!(sim2.at.distance(pts[2]) < MIN_TOLERANCE);
        assert_eq!(p.activity(), Activity::Standing);

        // A loop goes round: 10 → 11 → 12 → 10.
        let mut sim3 = Sim::new(Vec3::ZERO);
        sim3.links = Chain(sim.links.0.clone(), Vec::new(), Vec::new());
        sim3.links.0.insert(gid(12), (pts[2], Some(gid(10))));
        sim3.place_ref = Some(gid(10));
        let mut p = Procedure::new(ProcedureKind::Patrol);
        let mut order = Vec::new();
        for _ in 0..4000 {
            sim3.tick(&mut p, Some(pts[0]), 0.0, None);
            for (k, pt) in pts.iter().enumerate() {
                if sim3.at.distance(*pt) < MIN_TOLERANCE && order.last() != Some(&k) {
                    order.push(k);
                }
            }
        }
        assert!(order.windows(4).any(|w| w == [0, 1, 2, 0]), "{order:?}");
        assert!(!order.windows(3).any(|w| w == [1, 2, 1]), "{order:?}");
    }

    /// A patrol marker it cannot reach (in another space, off the
    /// navmesh): it waits and tries the chain again a few times, then
    /// stands, never walking the chain in place.
    #[test]
    fn a_patrol_that_cannot_walk_waits_then_stands() {
        let mut sim = Sim::new(Vec3::ZERO);
        sim.links
            .0
            .insert(gid(10), (Vec3::new(9e4, 0.0, 0.0), Some(gid(11))));
        sim.links
            .0
            .insert(gid(11), (Vec3::new(9e4, 900.0, 0.0), Some(gid(10))));
        sim.place_ref = Some(gid(10));
        let mut p = Procedure::new(ProcedureKind::Patrol);
        let mut walks = 0;
        for _ in 0..2000 {
            let o = sim.tick(&mut p, None, 0.0, None);
            if matches!(o, Order::Go { .. }) {
                walks += 1;
                sim.status = MoveStatus::Failed;
            }
        }
        assert!(walks <= usize::from(SEAT_TRIES), "{walks} walks");
        assert_eq!(p.activity(), Activity::Standing);
    }

    #[test]
    fn escort_waits_for_a_target_that_falls_behind() {
        let goal = Vec3::new(900.0, 0.0, 0.0);
        let mut sim = Sim::new(Vec3::ZERO);
        let mut p = Procedure::new(ProcedureKind::Escort);
        // Target close: goes.
        let o = sim.tick(&mut p, Some(goal), 0.0, Some(Vec3::new(-50.0, 0.0, 0.0)));
        assert!(matches!(o, Order::Go { .. }));
        // Target far behind: waits facing it.
        let far = Vec3::new(-700.0, 0.0, 0.0);
        let o = sim.tick(&mut p, Some(goal), 0.0, Some(far));
        let Order::Face(y) = o else { panic!("{o:?}") };
        assert!((y.abs() - std::f32::consts::PI).abs() < 0.1, "{y}");
        // Waiting on the way is not being there: a scene goes on waiting.
        assert_eq!(p.activity(), Activity::Going);
        // It comes within the wait distance but not the resume one: waits.
        let mid = sim.at - Vec3::new(480.0, 0.0, 0.0);
        assert!(matches!(
            sim.tick(&mut p, Some(goal), 0.0, Some(mid)),
            Order::Face(_)
        ));
        // Near again: goes on, and gets there.
        for _ in 0..300 {
            let near = sim.at - Vec3::new(100.0, 0.0, 0.0);
            sim.tick(&mut p, Some(goal), 0.0, Some(near));
        }
        assert!(sim.at.distance(goal) <= MIN_TOLERANCE + 1.0);
        // There, it stands, whoever it brought being far again.
        sim.tick(&mut p, Some(goal), 0.0, Some(far));
        assert_eq!(p.activity(), Activity::Standing);
    }

    /// Over its place or under it is not at it: it would stand there for
    /// good, its end never told.
    #[test]
    fn an_escort_beside_its_place_on_another_level_goes_on() {
        let mut sim = Sim::new(Vec3::ZERO);
        let mut p = Procedure::new(ProcedureKind::Escort);
        let above = Some(Vec3::new(200.0, 0.0, 200.0));
        let o = sim.tick(&mut p, above, 256.0, None);
        assert!(matches!(o, Order::Go { .. }), "{o:?}");
    }

    /// CK wiki "Package Flags": the preferred speed is kept throughout the
    /// package.
    #[test]
    fn an_escort_goes_at_its_package_s_speed() {
        let mut sim = Sim::new(Vec3::ZERO);
        let mut p = Procedure::new(ProcedureKind::Escort);
        // The stand-in world's package gait is a run.
        let o = sim.tick(&mut p, Some(Vec3::new(900.0, 0.0, 0.0)), 0.0, None);
        assert!(
            matches!(
                o,
                Order::Go {
                    gait: Gait::Run,
                    ..
                }
            ),
            "{o:?}"
        );
    }

    /// A walk that failed (a step, a body in the way) is taken up again:
    /// whoever waits for the escort to arrive would wait for ever.
    #[test]
    fn an_escort_that_failed_to_get_there_tries_again() {
        let goal = Vec3::new(900.0, 0.0, 0.0);
        let mut sim = Sim::new(Vec3::ZERO);
        let mut p = Procedure::new(ProcedureKind::Escort);
        let near = Some(Vec3::new(-50.0, 0.0, 0.0));
        sim.tick(&mut p, Some(goal), 0.0, near);
        sim.status = MoveStatus::Failed;
        let o = sim.tick(&mut p, Some(goal), 0.0, near);
        assert_eq!(o, Order::Stand);
        sim.status = MoveStatus::Idle;
        let again = (0..200)
            .map(|_| sim.tick(&mut p, Some(goal), 0.0, near))
            .any(|o| matches!(o, Order::Go { .. }));
        assert!(again, "stood for ever: {:?}", p.phase);
    }

    #[test]
    fn flee_runs_away_until_safe() {
        let from = Vec3::new(-100.0, 0.0, 0.0);
        let mut sim = Sim::new(Vec3::ZERO);
        let mut p = Procedure::new(ProcedureKind::Flee);
        let o = sim.tick(&mut p, None, 0.0, Some(from));
        let Order::Go { goal, gait, .. } = o else {
            panic!("{o:?}")
        };
        assert_eq!(gait, Gait::Run);
        assert!(goal.x > 0.0, "away from the threat: {goal}");
        // Far away already: stands.
        let mut sim = Sim::new(Vec3::new(FLEE_SAFE + 10.0, 0.0, 0.0));
        let mut p = Procedure::new(ProcedureKind::Flee);
        assert_eq!(sim.tick(&mut p, None, 0.0, Some(Vec3::ZERO)), Order::Stand);
    }

    #[test]
    fn dialogue_and_use_item_at_go_up_to_the_target_and_face_it() {
        let other = Vec3::new(500.0, 0.0, 0.0);
        for kind in [ProcedureKind::Dialogue, ProcedureKind::UseItemAt] {
            let mut sim = Sim::new(Vec3::ZERO);
            let mut p = Procedure::new(kind.clone());
            let mut o = Order::Stand;
            for _ in 0..200 {
                o = sim.tick(&mut p, None, 0.0, Some(other));
            }
            assert!(sim.at.distance(other) <= 130.0, "{kind:?} {}", sim.at);
            let Order::Face(y) = o else {
                panic!("{kind:?}: {o:?}")
            };
            assert!(y.abs() < 0.05, "{y}");
        }
    }

    #[test]
    fn wait_stands_where_it_is_inside_its_radius() {
        let mut sim = Sim::new(Vec3::new(10.0, 0.0, 0.0));
        let mut p = Procedure::new(ProcedureKind::Wait);
        assert_eq!(
            sim.tick(&mut p, Some(Vec3::ZERO), 100.0, None),
            Order::Stand
        );
        assert_eq!(p.activity(), Activity::Standing);
        let mut p = Procedure::new(ProcedureKind::Other("Orbit".into()));
        assert_eq!(sim.tick(&mut p, None, 0.0, None), Order::Stand);
    }

    #[test]
    fn a_failed_move_makes_travel_wait_and_sandbox_retry() {
        let mut sim = Sim::new(Vec3::ZERO);
        let mut p = Procedure::new(ProcedureKind::Travel);
        let goal = Some(Vec3::new(900.0, 0.0, 0.0));
        sim.tick(&mut p, goal, 0.0, None);
        sim.status = MoveStatus::Failed;
        assert_eq!(sim.tick(&mut p, goal, 0.0, None), Order::Stand);
        // Still on its way, and it asks again after a while.
        assert_eq!(p.activity(), Activity::Going);
        assert_eq!(p.finished(true), Some(false));
        sim.status = MoveStatus::Idle;
        let waited = (1..200)
            .find(|_| matches!(sim.tick(&mut p, goal, 0.0, None), Order::Go { .. }))
            .expect("asks again");
        // Ticks of 0.1 s.
        assert!((15..=50).contains(&waited), "{waited}");
        // Each failure in a row waits twice as long, up to four times.
        for (low, high) in [(35, 90), (75, 170), (75, 170)] {
            sim.status = MoveStatus::Failed;
            sim.tick(&mut p, goal, 0.0, None);
            sim.status = MoveStatus::Idle;
            let waited = (1..400)
                .find(|_| matches!(sim.tick(&mut p, goal, 0.0, None), Order::Go { .. }))
                .expect("asks again");
            assert!((low..=high).contains(&waited), "{waited}");
        }

        let mut p = Procedure::new(ProcedureKind::Sandbox);
        // Outside the area: goes.
        sim.tick(&mut p, Some(Vec3::new(900.0, 900.0, 0.0)), 50.0, None);
        sim.status = MoveStatus::Failed;
        sim.tick(&mut p, Some(Vec3::new(900.0, 900.0, 0.0)), 50.0, None);
        assert_eq!(p.activity(), Activity::Idling);
    }

    #[test]
    fn follow_uses_the_package_radii() {
        let mut sim = Sim::new(Vec3::ZERO);
        sim.allow.follow = Some((256, 384));
        let mut p = Procedure::new(ProcedureKind::Follow);
        let gait = |o| match o {
            Order::Go { gait, .. } => Some(gait),
            _ => None,
        };
        // Inside the minimum radius it stays; between them it walks, and
        // beyond the maximum it runs.
        let at = |x| Some(Vec3::new(x, 0.0, 0.0));
        assert_eq!(sim.tick(&mut p, None, 0.0, at(250.0)), Order::Stand);
        // A fresh one: the step between the two would count as running.
        let mut p = Procedure::new(ProcedureKind::Follow);
        assert_eq!(
            gait(sim.tick(&mut p, None, 0.0, at(350.0))),
            Some(Gait::Walk)
        );
        let mut p = Procedure::new(ProcedureKind::Follow);
        assert_eq!(
            gait(sim.tick(&mut p, None, 0.0, at(500.0))),
            Some(Gait::Run)
        );
    }

    #[test]
    fn a_follower_runs_when_its_target_does() {
        let mut sim = Sim::new(Vec3::ZERO);
        let mut p = Procedure::new(ProcedureKind::Follow);
        let mut x = 400.0;
        sim.tick(&mut p, None, 0.0, Some(Vec3::new(x, 0.0, 0.0)));
        // 37 units a tick of a tenth of a second: a running player.
        x += 37.0;
        assert!(matches!(
            sim.tick(&mut p, None, 0.0, Some(Vec3::new(x, 0.0, 0.0))),
            Order::Go {
                gait: Gait::Run,
                ..
            }
        ));
    }

    #[test]
    fn follow_keeps_near_the_target() {
        let mut sim = Sim::new(Vec3::ZERO);
        let mut p = Procedure::new(ProcedureKind::Follow);
        let mut target = Vec3::new(900.0, 0.0, 0.0);
        let o = sim.tick(&mut p, None, 0.0, Some(target));
        assert!(
            matches!(
                o,
                Order::Go {
                    gait: Gait::Run,
                    ..
                }
            ),
            "runs when far"
        );
        for _ in 0..300 {
            sim.tick(&mut p, None, 0.0, Some(target));
        }
        assert!(sim.at.distance(target) <= FOLLOW_NEAR + 1.0);
        assert_eq!(p.activity(), Activity::Standing);
        // The target steps a little: no move. Then far: follows at a walk.
        target.x += 100.0;
        assert_eq!(sim.tick(&mut p, None, 0.0, Some(target)), Order::Stand);
        target.x += 400.0;
        assert!(matches!(
            sim.tick(&mut p, None, 0.0, Some(target)),
            Order::Go {
                gait: Gait::Walk,
                ..
            }
        ));
    }
}
