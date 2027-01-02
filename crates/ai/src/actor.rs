//! The actors the AI runs, and the per-frame tick.
//!
//! Each [`AiActor`] has its packages, the running [`Procedure`], a
//! [`Mover`] for the move under way, a body and a [`GaitBlend`]. Each
//! frame [`Ai::tick`]:
//!
//! 1. re-evaluates the package of actors whose evaluation is due (every
//!    [`AiConfig::evaluate_every`] seconds, staggered, or when asked
//!    through [`Ai::evaluate_package`]), sending
//!    [`AiEvent::End`]/[`AiEvent::Change`]/[`AiEvent::Start`] when it
//!    changes, and asks the running package's branches again
//!    ([`Package::resolve_again`]);
//! 2. runs the procedure, finds paths for movers that need one: at most
//!    [`AiConfig::paths_per_tick`] new searches a frame and
//!    [`AiConfig::path_nodes_per_tick`] triangle expansions and
//!    string-pulling steps between all of them; a search that needs more
//!    carries on next frame (its actor standing), and gives up at
//!    [`AiConfig::path_limits`];
//! 3. moves the body.
//!
//! # Bodies and level of detail
//!
//! Actors within [`AiConfig::full_radius`] of the player, over resident
//! collision, move a capsule through the collision world
//! ([`sky_physics::Player`]: the same kinematic character controller as
//! the player, with the actor's movement speeds); they are ticked every
//! frame. The others move kinematically on the navmesh (their feet on
//! the triangle's plane) and are ticked every
//! [`AiConfig::far_every`]th frame with the time accumulated. A capsule
//! whose feet end up more than [`RESCUE_DEPTH`] below the navmesh under it
//! is put back on the navmesh (and counted), so an actor never falls out
//! of the world. A far actor passes shut gates and locked doors, so one
//! whose package comes from a default list ([`Package::default_list`])
//! does not walk for it until it has collision under it again. A horse
//! that draws a cart does not walk at all without it, near or far
//! ([`AiHost::draws_cart`]): the cart moves only over loaded ground, and a
//! horse walking on by itself leaves it behind and floats over the
//! triggers on its road.
//! TODO(unverified): the original loads the cells before its player moves
//! on, and no public source says what a horse does at one not loaded.
//!
//! The tick stops starting new actors once [`AiConfig::budget`] is spent;
//! the rest keep their time for the next frame, so the frame never waits
//! on the AI. One that waited is stepped with that time (a second at most),
//! and no further than the corner it walks to: a run would carry it past
//! its goal, back and past it again, for as long as the load lasts.
//!
//! # Capsules
//!
//! Each actor's body carries its capsule in the collision world (key: the
//! reference's FormID, see [`sky_physics::CollisionWorld::set_actor`]),
//! once the game has put one there for it: a capsule body moves it as it
//! steps and never walks through another's or the player's, a navmesh
//! body moves it along. Walking actors also steer around those near them
//! and around the player ([`avoid`]), and one blocked for good gives up
//! through its mover's stuck rule (a new path, then failure).
//!
//! # Unverified
//!
//! The evaluation interval, the radius, the far tick rate, the budget,
//! the event order (end, change, start), the capsule sizes, navmesh-only
//! (far) actors passing through one another, and facing-limited movement
//! (an actor moves along where it faces, slowing while it turns: no
//! strafing).

use std::collections::{BTreeSet, HashMap};
use std::f32::consts::{PI, TAU};
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::{Vec2, Vec3};
use sky_conditions::Cond;
use sky_loadorder::GlobalFormId;
use sky_physics::{
    CollisionWorld, Hull, MoveInput, Movement, PLAYER, Player, PlayerConfig, STEP, Speeds,
};

use crate::act::Act;
use crate::flight::{FlightSpeeds, Wish};
use crate::furniture::{FurnitureSet, MarkerUse, Seat};
use crate::greet::Greet;
use crate::locomotion::{ClipBlend, GaitBlend, Mover, Steer, turn_toward, within};
use crate::navmesh::{NavWorld, Path, PathError, PathLimits, PathSearch, STAND_TOLERANCE};
use crate::package::{Choice, Location, Package, ProcedureKind, Target, select};
use crate::procedure::{
    ACTIVATE_REACH, Activity, Allow, Links, MoveStatus, Order, Ordered, Phase, ProcInput,
    Procedure, arrival_tolerance,
};
use crate::rng::Rng;
use crate::time::{GameTime, SleepHours};
use sky_records::package::PackageSchedule;

/// A capsule this far (game units) below the navmesh is put back on it.
pub const RESCUE_DEPTH: f32 = 128.0;

/// A navmesh-only actor stepping at most this far (game units) off the
/// navmesh slides to its nearest point instead of stopping.
pub const SLIDE: f32 = 16.0;

/// Crowds: a walking actor steers around others within this distance
/// beyond both capsules' radii.
pub const AVOID_MARGIN: f32 = 48.0;

/// How far furniture is looked for around an "in cell" location's point.
pub const IN_CELL_AREA: f32 = 4096.0;
/// How near to its aim an actor turns before its act (radians).
const ACT_AIM: f32 = 0.2;

/// How far furniture is looked for around a package's place, at least.
pub const MIN_AREA: f32 = 256.0;

/// Tuning of the AI tick (see the module docs).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AiConfig {
    pub full_radius: f32,
    pub far_every: u32,
    pub evaluate_every: f32,
    pub paths_per_tick: usize,
    /// Triangles all path searches together expand or string-pull a
    /// frame; a search that needs more carries on next frame.
    pub path_nodes_per_tick: usize,
    pub path_limits: PathLimits,
    pub budget: Duration,
    /// When a sandbox that lets sleep has its actor sleep.
    pub sleep: SleepHours,
}

impl Default for AiConfig {
    fn default() -> Self {
        AiConfig {
            full_radius: 4096.0,
            far_every: 4,
            evaluate_every: 1.0,
            paths_per_tick: 4,
            path_nodes_per_tick: 4096,
            path_limits: PathLimits::default(),
            budget: Duration::from_millis(2),
            sleep: SleepHours::default(),
        }
    }
}

/// What the AI asks of the game.
pub trait AiHost {
    /// Whether the package's conditions pass, run on `actor`.
    fn conditions_pass(&mut self, actor: GlobalFormId, package: &Package) -> bool;
    /// Where a reference is (game units), when known.
    fn position_of(&mut self, reference: GlobalFormId) -> Option<Vec3>;
    /// The actor's linked reference (with `keyword`).
    fn linked_reference(
        &mut self,
        actor: GlobalFormId,
        keyword: Option<GlobalFormId>,
    ) -> Option<GlobalFormId>;
    /// Where `actor` heads for a package place at `reference`: the
    /// reference itself when it is in the actor's space; for one in
    /// another space (an interior, another worldspace) the host gives the
    /// way out toward it (a load door), or None. By default the
    /// reference's position.
    fn way_to(&mut self, actor: GlobalFormId, reference: GlobalFormId) -> Option<Vec3> {
        let _ = actor;
        self.position_of(reference)
    }
    /// Where `actor` heads for a package place in cell `cell` (an "in
    /// cell" location, or its editor location's cell): when the cell is
    /// in another space, a way into it (a load door). None (the default)
    /// keeps the rule for the actor's own space: its editor location in
    /// its editor cell, else where it stands.
    fn way_into(&mut self, actor: GlobalFormId, cell: GlobalFormId) -> Option<Vec3> {
        let _ = (actor, cell);
        None
    }
    /// Whether `cell` is in `actor`'s space. By default it is when there
    /// is no way into it.
    fn cell_here(&mut self, actor: GlobalFormId, cell: GlobalFormId) -> bool {
        self.way_into(actor, cell).is_none()
    }
    /// Whether `reference` is now in `actor`'s space, so that its
    /// position is a place `actor` can walk toward: a walk beyond the
    /// loaded navmesh is made to no other (an interior's coordinates are
    /// not the worldspace's). By default it is.
    fn shares_space(&mut self, actor: GlobalFormId, reference: GlobalFormId) -> bool {
        let _ = (actor, reference);
        true
    }
    /// Whether `actor` may take the furniture `reference`
    /// ([`crate::procedure::Links::may_use`]). By default it may.
    fn may_use(&mut self, actor: GlobalFormId, reference: GlobalFormId) -> bool {
        let _ = (actor, reference);
        true
    }
    /// Whether the actor (or its base or race) has `keyword`, for the
    /// furniture markers that ask one. By default it has none.
    fn has_keyword(&mut self, actor: GlobalFormId, keyword: GlobalFormId) -> bool {
        let _ = (actor, keyword);
        false
    }
    /// Whether `actor` is a horse with a cart tied to it: the cart moves
    /// over loaded ground only, so the horse waits for it (see the module
    /// docs). By default none is.
    fn draws_cart(&mut self, actor: GlobalFormId) -> bool {
        let _ = actor;
        false
    }
    /// Whether procedure-tree branch conditions pass, run on `actor`
    /// (see [`Package::resolve`]). By default they do.
    fn branch_conditions_pass(
        &mut self,
        actor: GlobalFormId,
        package: GlobalFormId,
        conditions: &[sky_conditions::Cond],
    ) -> bool {
        let _ = (actor, package, conditions);
        true
    }
}

/// A procedure's questions about references, answered by the host.
struct HostLinks<'a> {
    host: &'a mut dyn AiHost,
    actor: GlobalFormId,
}

impl Links for HostLinks<'_> {
    fn next(&mut self, reference: GlobalFormId) -> Option<GlobalFormId> {
        self.host.linked_reference(reference, None)
    }
    fn position(&mut self, reference: GlobalFormId) -> Option<Vec3> {
        self.host.position_of(reference)
    }
    fn here(&mut self, reference: GlobalFormId) -> bool {
        is_here(self.host, self.actor, reference)
    }
    fn may_use(&mut self, reference: GlobalFormId) -> bool {
        self.host.may_use(self.actor, reference)
    }
    fn has_keyword(&mut self, keyword: GlobalFormId) -> bool {
        self.host.has_keyword(self.actor, keyword)
    }
}

/// Whether the way to `reference` is the reference itself, in the actor's
/// space.
fn is_here(host: &mut dyn AiHost, actor: GlobalFormId, reference: GlobalFormId) -> bool {
    let at = host.position_of(reference);
    at.is_some() && host.way_to(actor, reference) == at && host.shares_space(actor, reference)
}

/// A package change, or what a package has its actor do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiEvent {
    /// An `Activate` procedure reached its target: the actor activates it
    /// (told before the package's `End`).
    Activate {
        actor: GlobalFormId,
        target: GlobalFormId,
    },
    /// `OnPackageEnd(old)`: the procedure got done, or, for one whose end
    /// is not told apart, the package is taken away.
    End {
        actor: GlobalFormId,
        package: GlobalFormId,
    },
    /// `OnPackageChange(old)`.
    Change {
        actor: GlobalFormId,
        package: GlobalFormId,
    },
    /// `OnPackageStart(new)`.
    Start {
        actor: GlobalFormId,
        package: GlobalFormId,
    },
}

/// One actor to run.
#[derive(Debug, Clone)]
pub struct ActorSpec {
    pub reference: GlobalFormId,
    pub packages: Vec<Package>,
    /// Editor location (feet).
    pub feet: Vec3,
    /// Heading: radians counter-clockwise from +x.
    pub yaw: f32,
    pub editor_cell: Option<GlobalFormId>,
    pub cell: Option<GlobalFormId>,
    pub capsule: PlayerConfig,
    /// The other movement types its race switches to.
    pub modes: MovementModes,
}

/// The movement types a race switches to, besides the default type its
/// capsule moves with ([`PlayerConfig::movement`]): a type left `None`
/// is not switched to, the default stays.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MovementModes {
    /// What it moves at in combat (a giant runs at its combat run only
    /// then).
    pub combat: Option<Movement>,
    /// What it moves at sneaking.
    pub sneak: Option<Movement>,
    /// What it moves at swimming.
    pub swim: Option<Movement>,
    /// How it flies, for a race with a flying type
    /// ([`crate::flight::Flier`]).
    pub flight: Option<FlightSpeeds>,
}

/// How the actor holds its body, for the movement type it moves with
/// ([`Ai::set_stance`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Stance {
    #[default]
    Standing,
    Sneaking,
    Swimming,
}

/// How an actor's body moves.
enum Body {
    Physics(Box<Player>),
    Kinematic(Vec3),
}

impl std::fmt::Debug for Body {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Body::Physics(p) => write!(f, "Physics({:?})", p.feet()),
            Body::Kinematic(at) => write!(f, "Kinematic({at:?})"),
        }
    }
}

impl Body {
    fn feet(&self) -> Vec3 {
        match self {
            Body::Physics(p) => p.feet(),
            Body::Kinematic(at) => *at,
        }
    }
}

/// What an actor was doing, for saves: the package it ran, the seed its
/// procedure tree was resolved with and where its procedure was
/// ([`Ai::memories`]). Given back with [`Ai::restore`], an actor whose
/// package is still the one chosen resumes it (no `OnPackageStart`, the
/// procedure goes on from its phase: a seated actor stays seated, one
/// walking walks on to the same goal, a patrol keeps its trail); one
/// whose package changed starts the new one as usual.
#[derive(Debug, Clone, PartialEq)]
pub struct ActorMemory {
    pub reference: GlobalFormId,
    pub package: GlobalFormId,
    /// What the package's procedure tree was resolved with.
    pub seed: u32,
    pub procedure: Procedure,
    /// Heading, radians counter-clockwise from +x.
    pub yaw: f32,
    /// The actor's random generator ([`Rng::state`]).
    pub rng: u64,
    /// Seconds to the next package evaluation.
    pub evaluate_in: f32,
    /// The side it enters the marker its procedure holds or heads for
    /// from (None: the marker's default, or no marker).
    pub side: Option<crate::furniture::Side>,
    /// A script moved it or its horse during that package: it stays off
    /// the horse ([`Ai::unseat`]).
    pub unseated: bool,
    /// The package told its end ([`AiEvent::End`]): another of its
    /// branches running since does not tell it again.
    pub told: bool,
    /// Which of the procedure tree's branches ran
    /// ([`Package::saved_choice`]).
    pub branch: Option<u32>,
}

/// Counters of one actor.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ActorStats {
    pub walked: f32,
    pub paths: u32,
    pub path_failures: u32,
    pub rescues: u32,
    /// Lowest feet height relative to the navmesh under them.
    pub lowest_below_nav: f32,
    pub package_changes: u32,
}

/// A running actor. See the module docs.
#[derive(Debug)]
pub struct AiActor {
    pub reference: GlobalFormId,
    pub packages: Vec<Package>,
    pub editor_feet: Vec3,
    pub editor_cell: Option<GlobalFormId>,
    pub cell: Option<GlobalFormId>,
    capsule: PlayerConfig,
    /// What others meet of it, as the collision world has it after the
    /// last tick (not saved: made again with its capsule).
    hull: Option<Arc<Hull>>,
    modes: MovementModes,
    stance: Stance,
    current: Option<usize>,
    /// What the running package's tree chose.
    choice: Option<Choice>,
    procedure: Option<Procedure>,
    /// The marker whose pose the actor holds.
    using: Option<Seat>,
    /// The pose held: what the marker is for, and whether the furniture
    /// is a bedroll.
    pose: Option<(MarkerUse, crate::furniture::Side, bool)>,
    /// The seed the package's procedure tree was resolved with.
    seed: u32,
    /// What it was doing in a save, until its first package evaluation
    /// ([`Ai::restore`]).
    memory: Option<ActorMemory>,
    /// The reference the package names as its place or target.
    place_ref: Option<GlobalFormId>,
    /// The reference the package names as its target.
    target_ref: Option<GlobalFormId>,
    /// How far around the centre furniture is looked for.
    area: f32,
    /// A walk the game asked for ([`Ai::detour`]), over the procedure.
    detour: Option<Vec3>,
    /// What the game's combat has it do ([`Ai::set_combat`]), over the
    /// procedure and any detour.
    combat: Option<Order>,
    mover: Option<Mover>,
    /// The path search for the mover, run a slice a frame.
    search: Option<PathSearch>,
    status: MoveStatus,
    centre: Option<Vec3>,
    /// The rest after a search beyond the loaded mesh found no way.
    far_rest: FarRest,
    /// The centre is the package's own place, not the way out toward it
    /// nor what stands in for a place not found.
    at_place: bool,
    target: Option<Vec3>,
    body: Body,
    yaw: f32,
    blend: GaitBlend,
    rng: Rng,
    /// Seconds to the next package evaluation.
    evaluate_in: f32,
    /// Seconds accumulated for a far actor.
    pending: f32,
    /// Its turn came with the frame's time spent: it runs as soon as
    /// there is time.
    owed: bool,
    /// Held by the game ([`Ai::hold`]): not ticked.
    held: bool,
    /// The horse of its reference ([`Ai::set_horse`]).
    horse: Option<GlobalFormId>,
    /// On that horse now ([`Ai::seat_riders`]), and one some rider is on.
    mounted: bool,
    ridden: bool,
    /// The package during which a script moved it or its horse: it stays
    /// off until another runs.
    unseated: Option<GlobalFormId>,
    /// The rider's package a ridden horse walks for.
    rein: Option<GlobalFormId>,
    /// On a vehicle ([`Ai::ride`]).
    riding: bool,
    /// Flying under the game's control ([`Ai::set_flying`]): its package
    /// is chosen, but nothing else is ticked.
    flying: bool,
    /// What its package asks of a flier ([`AiActor::flight_wish`]).
    wish: Option<Wish>,
    /// A flier that hangs where its hover asks ([`Ai::set_hovering`]).
    hovering: bool,
    /// Talking with the player ([`Ai::talk`]): its package waits, it
    /// stands and turns to this heading (radians, `atan2(y, x)`).
    talking: Option<f32>,
    /// The first package is a scene's ([`Ai::set_scene_package`]).
    scene_package: bool,
    /// The scene's package that runs was given again: its place and
    /// target are taken again at the next look.
    rebound: bool,
    /// How many of the packages, after the scene's, quest aliases gave
    /// ([`Ai::set_alias_packages`]).
    alias_packages: usize,
    /// A scene's or an alias's package that was taken away while it ran,
    /// its end not yet told.
    ended: Option<GlobalFormId>,
    /// The end of the package that runs was told ([`AiEvent::End`]).
    finished: bool,
    /// The package that runs greets ([`crate::greet`]) or acts
    /// ([`crate::act`]): it is done when the game says so, whatever its
    /// procedure does.
    greets: bool,
    greeted: bool,
    /// Root motion still to apply ([`Ai::shove`]).
    shove: Vec3,
    /// The speed the animation moves the actor at, and the seconds since
    /// it was told ([`Ai::set_pace`]).
    pace: Option<(f32, f32)>,
    /// [`Ai::set_speed_mult`].
    speed_mult: f32,
    pub stats: ActorStats,
}

impl AiActor {
    pub fn feet(&self) -> Vec3 {
        self.body.feet()
    }

    pub fn yaw(&self) -> f32 {
        self.yaw
    }

    /// [`Ai::is_flying`] of this one.
    pub fn flying(&self) -> bool {
        self.flying
    }

    /// The way left of the walk under way, along its path; None without
    /// one.
    pub fn way_left(&self) -> Option<f32> {
        self.mover.as_ref()?.left(self.feet())
    }

    /// How the move its package or the game asked for goes, and where to.
    pub fn moving(&self) -> (MoveStatus, Option<Vec3>) {
        (self.status, self.mover.as_ref().map(|m| m.goal))
    }

    /// The package running, if any.
    pub fn package(&self) -> Option<&Package> {
        self.packages.get(self.current?)
    }

    /// The procedure and target of the running package, as its tree's
    /// branches chose them; None before the first evaluation.
    pub fn choice(&self) -> Option<&Choice> {
        self.choice.as_ref()
    }

    pub fn activity(&self) -> Option<Activity> {
        self.procedure.as_ref().map(Procedure::activity)
    }

    /// The procedure the running package chose (by its branch
    /// conditions).
    pub fn procedure_kind(&self) -> Option<&crate::ProcedureKind> {
        self.procedure.as_ref().map(|p| &p.kind)
    }

    /// Where the target of the act its package still owes is.
    pub fn act_at(&self) -> Option<Vec3> {
        self.act_pending()?;
        self.target
    }

    /// What its package asks of a flier: to orbit or hover where the
    /// package says, to perch at the place it sits, or nothing (a package
    /// on foot: a flier in the air comes down). Set whenever the package
    /// is chosen and a flying actor's package is still chosen
    /// ([`Ai::set_flying`]).
    pub fn flight_wish(&self) -> Option<Wish> {
        self.wish
    }

    /// The furniture marker whose pose it holds.
    pub fn using(&self) -> Option<Seat> {
        self.using
    }

    /// The pose it holds on a marker: what the marker is for, the side
    /// it was entered from, and whether it is a bedroll.
    pub fn pose(&self) -> Option<(MarkerUse, crate::furniture::Side, bool)> {
        self.pose
    }

    fn act_pending(&self) -> Option<(GlobalFormId, Act)> {
        let p = self.package()?;
        let pending = self.greets && !self.finished && !self.greeted && !self.rebound;
        let act = p.act?;
        pending.then_some((p.id, act))
    }

    /// [`Procedure::finished`] of what it runs.
    fn finished_now(&self) -> Option<bool> {
        if self.greets {
            return Some(self.greeted);
        }
        let repeat = self.choice.as_ref().is_none_or(|c| c.allow.repeat);
        self.procedure.as_ref()?.finished(repeat)
    }

    /// Whether the package's procedure got done with the actor where it is
    /// to be. A travel or an escort that only stands (a place not found,
    /// a door on the way) has not arrived.
    fn done_now(&self) -> bool {
        if self.greets {
            return self.greeted;
        }
        self.finished_now() == Some(true)
            && self.combat.is_none()
            && (!self.procedure.as_ref().is_some_and(goes_to_place) || self.at_own_place())
            && (!self.activates() || self.at_target())
    }

    fn activates(&self) -> bool {
        (self.procedure.as_ref()).is_some_and(|p| p.kind == ProcedureKind::Activate)
    }

    fn at_target(&self) -> bool {
        let feet = self.feet();
        self.target.is_some_and(|t| {
            feet.truncate().distance(t.truncate()) <= ACTIVATE_REACH
                && (t.z - feet.z).abs() <= ACTIVATE_REACH
        })
    }

    fn at_own_place(&self) -> bool {
        self.at_place && self.centre.is_some() && !self.short_of_place()
    }

    /// Farther than it counts as there from the point it was sent to.
    fn short_of_place(&self) -> bool {
        let radius = self
            .choice
            .as_ref()
            .and_then(|c| c.location)
            .map_or(0.0, |l| l.radius);
        let feet = self.feet();
        self.centre
            .is_some_and(|c| !within(feet, c, arrival_tolerance(radius)))
    }

    /// The hull others meet in place of its capsule ([`sky_physics::Hull`]).
    pub fn hull(&self) -> Option<&Arc<Hull>> {
        self.hull.as_ref()
    }

    /// Its character controller (scaled to its size).
    pub fn capsule(&self) -> &PlayerConfig {
        &self.capsule
    }

    /// The movement types its race switches to.
    pub fn modes(&self) -> &MovementModes {
        &self.modes
    }

    /// How it holds its body ([`Ai::set_stance`]).
    pub fn stance(&self) -> Stance {
        self.stance
    }

    /// How it flies, if its race flies.
    pub fn flight_speeds(&self) -> Option<FlightSpeeds> {
        self.modes.flight
    }

    /// The movement type it moves with now: swimming, sneaking, the
    /// combat type while the game has it fight, else the default type
    /// (the capsule's). A type its race does not switch to is the
    /// default.
    pub fn movement(&self) -> Movement {
        let m = &self.modes;
        match self.stance {
            Stance::Swimming => m.swim,
            Stance::Sneaking => m.sneak,
            Stance::Standing => None,
        }
        .or(if self.combat.is_some() {
            m.combat
        } else {
            None
        })
        .unwrap_or(self.capsule.movement)
    }

    /// How fast it turns now (radians a second): its movement type's
    /// rate for running while it runs along, else its rate on the spot,
    /// the running one for a fighter. A type has no rate for walking
    /// along: the one on the spot walking is taken.
    /// TODO(unverified): which of the three the original takes when, and
    /// which movement type it holds between swings.
    fn turn_rate(&self, gait: sky_physics::Gait, moving: bool) -> f32 {
        let turn = self.movement().turn;
        match (moving, gait) {
            (true, sky_physics::Gait::Walk) => turn.standing_walk,
            (true, _) => turn.moving_run,
            (false, sky_physics::Gait::Walk) if self.combat.is_none() => turn.standing_walk,
            (false, _) => turn.standing_run,
        }
    }

    /// The horse it is on.
    pub fn mount(&self) -> Option<GlobalFormId> {
        self.horse.filter(|_| self.mounted)
    }

    /// Whether a rider is on it.
    pub fn is_ridden(&self) -> bool {
        self.ridden
    }

    /// Whether it can be on a horse, or be one that is ridden.
    fn free_to_ride(&self) -> bool {
        !self.held && !self.riding && !self.flying && self.combat.is_none()
    }

    /// Ends the walk under way.
    fn halt(&mut self) {
        self.mover = None;
        self.search = None;
        self.status = MoveStatus::Idle;
    }

    pub fn has_capsule(&self) -> bool {
        matches!(self.body, Body::Physics(_))
    }

    /// The clips to draw it with.
    pub fn clips(&self) -> ClipBlend {
        self.blend.blend()
    }

    /// Horizontal speed (smoothed), game units per second.
    pub fn speed(&self) -> f32 {
        self.blend.speed()
    }

    /// The speed the actor is asked to move at (smoothed): the speed
    /// variables of its behavior graph. It follows the gait, and not what
    /// the animation's pace actually moved the actor at ([`Ai::set_pace`]).
    pub fn drive_speed(&self) -> f32 {
        self.blend.command()
    }

    /// Where the running package is centred.
    pub fn centre(&self) -> Option<Vec3> {
        self.centre
    }

    /// The path of the move under way.
    pub fn path(&self) -> Option<&crate::navmesh::Path> {
        self.mover.as_ref().and_then(Mover::path)
    }

    /// The corner of its path the actor heads for.
    pub fn next_corner(&self) -> Option<Vec3> {
        self.mover.as_ref().and_then(Mover::next_corner)
    }
}

/// One frame of the world, for [`Ai::tick`].
pub struct Frame<'a> {
    /// Real seconds since the last tick.
    pub dt: f32,
    pub time: GameTime,
    pub nav: &'a NavWorld,
    pub collision: Option<&'a mut CollisionWorld>,
    /// The player's feet.
    pub player: Vec3,
    /// Whether the collision around a point is resident.
    pub ground_ready: &'a dyn Fn(Vec3) -> bool,
}

/// What one tick did.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TickStats {
    pub actors: usize,
    pub full: usize,
    pub far: usize,
    /// Actors whose time was carried over (budget spent, or far).
    pub deferred: usize,
    pub paths: usize,
    pub path_time: Duration,
    /// Path work done: triangle expansions plus string-pulling steps
    /// (what [`AiConfig::path_nodes_per_tick`] bounds).
    pub path_nodes: usize,
    pub path_failures: usize,
    /// Path searches that had to wait for the next frame.
    pub paths_waiting: usize,
    /// The share of `time` spent moving bodies (the character controller,
    /// or the navmesh step for those without collision).
    pub walking: Duration,
    pub time: Duration,
}

/// The AI of the loaded actors. See the module docs.
#[derive(Debug, Default)]
pub struct Ai {
    pub config: AiConfig,
    actors: Vec<AiActor>,
    /// The furniture and idle markers of the loaded cells.
    pub furniture: FurnitureSet,
    /// The falls that ended in the last tick ([`Ai::falls`]).
    falls: Vec<(GlobalFormId, f32)>,
    frame: u64,
    /// The first actor the last frame had no time for.
    resume: Option<usize>,
    /// Memories of a save for actors not added yet ([`Ai::restore`]),
    /// and those removed actors had not taken. Kept until the actor is
    /// added again, with no age limit (bounded by [`MAX_MEMORIES`]).
    memories: HashMap<GlobalFormId, ActorMemory>,
    /// Who a script restrains ([`Ai::set_restrained`]).
    restrained: BTreeSet<GlobalFormId>,
}

/// Memories kept at most for actors not added yet.
pub const MAX_MEMORIES: usize = 1 << 14;

/// Keeps the memory `a` had not taken yet among those of actors not
/// added (within [`MAX_MEMORIES`]).
fn park(memories: &mut HashMap<GlobalFormId, ActorMemory>, a: &AiActor) {
    let Some(m) = &a.memory else {
        return;
    };
    if memories.len() < MAX_MEMORIES || memories.contains_key(&m.reference) {
        memories.insert(m.reference, m.clone());
    }
}

fn heading(yaw: f32) -> Vec2 {
    Vec2::new(yaw.cos(), yaw.sin())
}

impl Ai {
    pub fn new(config: AiConfig) -> Ai {
        Ai {
            config,
            actors: Vec::new(),
            furniture: FurnitureSet::new(),
            falls: Vec::new(),
            frame: 0,
            resume: None,
            memories: HashMap::new(),
            restrained: BTreeSet::new(),
        }
    }

    /// What each actor running a package is doing, by reference (see
    /// [`ActorMemory`]). Memories not used yet are kept too, so a save
    /// right after a load loses none. At most [`MAX_MEMORIES`] (what a
    /// load takes), those of the actors running first.
    pub fn memories(&self) -> Vec<ActorMemory> {
        let mut out: Vec<ActorMemory> = self
            .actors
            .iter()
            .filter_map(|a| {
                if let Some(m) = &a.memory {
                    return Some(m.clone());
                }
                Some(ActorMemory {
                    reference: a.reference,
                    package: a.package()?.id,
                    seed: a.seed,
                    // A package given again starts anew at the next
                    // look: what it did was for the old place.
                    procedure: a.procedure.as_ref().map(|p| match a.rebound {
                        true => Procedure {
                            ordered: p.ordered,
                            ..Procedure::new(p.kind.clone())
                        },
                        false => p.clone(),
                    })?,
                    yaw: a.yaw,
                    rng: a.rng.state(),
                    evaluate_in: a.evaluate_in,
                    side: a
                        .procedure
                        .as_ref()
                        .and_then(Procedure::seat)
                        .and_then(|s| self.furniture.side(s)),
                    unseated: a.unseated == Some(a.package()?.id),
                    // A scene's package given again and not looked at
                    // yet has its end still to tell.
                    told: a.finished && !a.rebound,
                    branch: (a.choice.as_ref()).and_then(|c| a.package()?.branch_of(c)),
                })
            })
            .chain(
                self.memories
                    .values()
                    .filter(|m| self.actor(m.reference).is_none())
                    .cloned(),
            )
            .take(MAX_MEMORIES)
            .collect();
        out.sort_by_key(|m| m.reference);
        out
    }

    /// Gives actors what they were doing in a save ([`ActorMemory`]):
    /// those running now take it at their next package evaluation, the
    /// others when they are added. Replaces memories given before.
    pub fn restore(&mut self, memories: Vec<ActorMemory>) {
        self.memories.clear();
        let running: HashMap<GlobalFormId, usize> = self
            .actors
            .iter()
            .enumerate()
            .map(|(i, a)| (a.reference, i))
            .collect();
        for m in memories.into_iter().take(MAX_MEMORIES) {
            match running.get(&m.reference).map(|&i| &mut self.actors[i]) {
                Some(a) => {
                    a.evaluate_in = a.evaluate_in.min(0.0);
                    a.memory = Some(m);
                }
                None => {
                    self.memories.insert(m.reference, m);
                }
            }
        }
    }

    pub fn actors(&self) -> &[AiActor] {
        &self.actors
    }

    pub fn actor(&self, reference: GlobalFormId) -> Option<&AiActor> {
        self.actors.iter().find(|a| a.reference == reference)
    }

    /// Adds an actor (replacing one with the same reference).
    pub fn add(&mut self, spec: ActorSpec) {
        self.remove(spec.reference);
        let mut rng = Rng::new(spec.reference.0 ^ 0x5eed);
        let evaluate_in = rng.range(0.0, self.config.evaluate_every.max(0.0));
        let memory = self.memories.remove(&spec.reference);
        let movement: Movement = spec.capsule.movement;
        let blend = GaitBlend::new(&movement, f64::from(rng.range(0.0, 10.0)));
        self.actors.push(AiActor {
            reference: spec.reference,
            packages: spec.packages,
            editor_feet: spec.feet,
            editor_cell: spec.editor_cell,
            cell: spec.cell,
            capsule: spec.capsule,
            hull: None,
            modes: spec.modes,
            stance: Stance::Standing,
            current: None,
            choice: None,
            procedure: None,
            using: None,
            pose: None,
            seed: 0,
            memory,
            place_ref: None,
            target_ref: None,
            area: MIN_AREA,
            detour: None,
            combat: None,
            mover: None,
            search: None,
            status: MoveStatus::Idle,
            centre: None,
            at_place: false,
            far_rest: FarRest::default(),
            target: None,
            body: Body::Kinematic(spec.feet),
            yaw: spec.yaw,
            blend,
            rng,
            // The first evaluation happens on the first tick.
            evaluate_in: -evaluate_in,
            pending: 0.0,
            owed: false,
            held: false,
            horse: None,
            mounted: false,
            ridden: false,
            unseated: None,
            rein: None,
            riding: false,
            flying: false,
            hovering: false,
            wish: None,
            talking: None,
            scene_package: false,
            rebound: false,
            alias_packages: 0,
            ended: None,
            finished: false,
            greets: false,
            greeted: false,
            shove: Vec3::ZERO,
            pace: None,
            speed_mult: 1.0,
            stats: ActorStats::default(),
        });
    }

    /// Drops the actor `reference`. A memory of a save it had not taken
    /// yet is kept for when it is added again.
    pub fn remove(&mut self, reference: GlobalFormId) {
        let memories = &mut self.memories;
        self.actors.retain(|a| {
            if a.reference != reference {
                return true;
            }
            park(memories, a);
            false
        });
        self.furniture.release(reference);
    }

    /// Drops every actor `keep` refuses (keeping their memories as
    /// [`Ai::remove`] does).
    pub fn retain(&mut self, mut keep: impl FnMut(&AiActor) -> bool) {
        let furniture = &mut self.furniture;
        let memories = &mut self.memories;
        self.actors.retain(|a| {
            let k = keep(a);
            if !k {
                furniture.release(a.reference);
                park(memories, a);
            }
            k
        });
    }

    /// [`FurnitureSet::hold_height`] for the seat an actor is on, moving
    /// it with its marker at once: one held by its enter clip is not
    /// ticked, and would stand a frame at the old height when let go.
    pub fn hold_height(&mut self, seat: Seat, held: f32) {
        if !self.furniture.hold_height(seat, held) {
            return;
        }
        let Some(at) = self.furniture.marker(seat).map(|m| m.at) else {
            return;
        };
        for a in self.actors.iter_mut().filter(|a| a.using == Some(seat)) {
            a.body = Body::Kinematic(at);
        }
    }

    /// `EvaluatePackage`: re-evaluate on the next tick.
    pub fn evaluate_package(&mut self, reference: GlobalFormId) {
        if let Some(a) = self.actors.iter_mut().find(|a| a.reference == reference) {
            a.evaluate_in = 0.0;
        }
    }

    /// `actor` activated `furniture`: it walks to a free marker of it and
    /// takes it ([`Procedure::order_furniture`]). False when it cannot:
    /// no marker is free (or its furniture is not loaded), it has no
    /// procedure to hold it, or it fights, rides or is restrained. One
    /// already on it or on its way there goes on.
    pub fn use_furniture(&mut self, actor: GlobalFormId, furniture: GlobalFormId) -> bool {
        let restrained = self.restrained.contains(&actor);
        let Some(a) = self.actors.iter_mut().find(|a| a.reference == actor) else {
            return false;
        };
        let at = a.feet();
        let on = a.using.is_some_and(|s| s.furniture == furniture);
        let Some(p) = a.procedure.as_mut() else {
            return on;
        };
        if on {
            return true;
        }
        if p.seat().is_some_and(|s| s.furniture == furniture) {
            p.ordered = Some(Ordered::new(furniture));
            return true;
        }
        let free = (self.furniture).free(actor, at, f32::MAX, at, Some(furniture), |_, _| true);
        if restrained || a.mounted || a.combat.is_some() || free.is_empty() {
            return false;
        }
        p.order_furniture(furniture);
        true
    }

    /// Whether `actor`, who has sat down on `furniture`, activated it to
    /// get there ([`Ai::use_furniture`]): sitting down then activates it
    /// no second time. Told once.
    pub fn sat_as_ordered(&mut self, actor: GlobalFormId, furniture: GlobalFormId) -> bool {
        let a = self.actors.iter_mut().find(|a| a.reference == actor);
        let told = a.and_then(|a| a.procedure.as_mut()?.ordered.as_mut());
        match told {
            Some(o) if o.furniture == furniture && !o.sat => {
                o.sat = true;
                true
            }
            _ => false,
        }
    }

    /// `actor`'s graph got up from its furniture by itself
    /// ([`Procedure::clip_over`]).
    pub fn furniture_clip_over(&mut self, actor: GlobalFormId) {
        let Some(a) = self.actors.iter_mut().find(|a| a.reference == actor) else {
            return;
        };
        if a.using.is_some() && a.procedure.as_mut().is_some_and(Procedure::clip_over) {
            self.furniture.release(actor);
        }
    }

    /// Tells the AI how an actor holds its body: sneaking and swimming
    /// move at their own movement types, where its race has them.
    pub fn set_stance(&mut self, reference: GlobalFormId, stance: Stance) {
        if let Some(a) = self.actors.iter_mut().find(|a| a.reference == reference) {
            a.stance = stance;
        }
    }

    /// Changes an actor's controller (its size changed); a capsule in
    /// the collision world is made again at its feet.
    pub fn set_capsule(&mut self, reference: GlobalFormId, capsule: PlayerConfig) {
        if let Some(a) = self.actors.iter_mut().find(|a| a.reference == reference) {
            a.capsule = capsule;
            if let Body::Physics(p) = &a.body {
                let feet = p.feet();
                a.body = Body::Physics(Box::new(capsule_body(capsule, feet, reference)));
            }
        }
    }

    /// Has an actor walk to `goal` before its procedure goes on (None:
    /// stop such a walk). It ends on arrival, or when the walk fails.
    pub fn detour(&mut self, reference: GlobalFormId, goal: Option<Vec3>) {
        if let Some(a) = self.actors.iter_mut().find(|a| a.reference == reference) {
            if goal.is_none() {
                end_detour(a, &mut self.furniture);
                return;
            }
            if a.detour != goal {
                a.halt();
            }
            a.detour = goal;
        }
    }

    /// Has an actor fight: `order` (approach, face, flee) replaces what
    /// its procedure would do until set back to None. The procedure keeps
    /// its state and goes on afterwards.
    pub fn set_combat(&mut self, reference: GlobalFormId, order: Option<Order>) {
        if let Some(a) = self.actors.iter_mut().find(|a| a.reference == reference) {
            if order.is_none() && a.combat.is_some() {
                a.mover = None;
                a.search = None;
                a.status = MoveStatus::Idle;
                // The fight got it up: going on with its marker would put
                // it back on it from wherever it stands now.
                let on_marker = |p: &Procedure| matches!(p.phase, Phase::Using { .. });
                if a.using.is_none() && a.procedure.as_ref().is_some_and(on_marker) {
                    leave_marker(a, &mut self.furniture);
                }
            }
            a.combat = order;
        }
    }

    /// `reference` is in `cell` now: it goes with that cell when it
    /// unloads, not with the one it was added in.
    pub fn set_cell(&mut self, reference: GlobalFormId, cell: GlobalFormId) {
        if let Some(a) = self.actors.iter_mut().find(|a| a.reference == reference) {
            a.cell = Some(cell);
        }
    }

    /// The combat order of an actor ([`Ai::set_combat`]).
    pub fn combat(&self, reference: GlobalFormId) -> Option<Order> {
        self.actor(reference).and_then(|a| a.combat)
    }

    /// Whether the walk its combat order asks has stopped: at the goal,
    /// or with no way there ([`Ai::set_combat`]).
    pub fn combat_stopped(&self, reference: GlobalFormId) -> bool {
        self.actor(reference)
            .is_some_and(|a| a.combat.is_some() && a.status == MoveStatus::Arrived)
    }

    /// Whether an actor is on a walk asked by [`Ai::detour`].
    pub fn on_detour(&self, reference: GlobalFormId) -> bool {
        self.actor(reference).is_some_and(|a| a.detour.is_some())
    }

    /// The actors a script restrains (`Actor.SetRestrained`), all of them
    /// at once: they go on picking packages and talk, but neither walk nor
    /// turn (CK wiki "SetRestrained - Actor"). A knocked down one still
    /// falls and gets up. TODO(unverified): that the original keeps the
    /// heading too.
    pub fn set_restrained(&mut self, restrained: &BTreeSet<GlobalFormId>) {
        if self.restrained != *restrained {
            self.restrained.clone_from(restrained);
        }
    }

    /// `reference` was staggered off its furniture: outside a fight it
    /// lets the marker go and its procedure starts over, so it sits down
    /// again. False when it is on none or fights.
    /// TODO(unverified): what the game does with a seat staggered out of.
    pub fn knock_off(&mut self, reference: GlobalFormId) -> bool {
        let Some(a) = self.actors.iter_mut().find(|a| a.reference == reference) else {
            return false;
        };
        let seated = a.pose.is_some_and(|p| p.0 != MarkerUse::Stand);
        if !seated || a.combat.is_some() {
            return false;
        }
        leave_marker(a, &mut self.furniture);
        if let Some(p) = a.procedure.as_mut() {
            p.reel(&mut a.rng);
        }
        true
    }

    /// Holds `reference` where it is (`held`) or lets it go on: a held
    /// actor is not ticked, so it neither moves nor changes what it does
    /// (the game holds an actor while it plays an animation that must
    /// end first, such as getting up from a chair).
    pub fn hold(&mut self, reference: GlobalFormId, held: bool) {
        if let Some(a) = self.actors.iter_mut().find(|a| a.reference == reference) {
            a.held = held;
        }
    }

    /// The horse `rider` rides when its package asks it to, from its
    /// reference (`XHOR`). While the running package asks
    /// ([`Allow::ride`]) and both are run, free of a fight, a vehicle and
    /// the like, the horse walks the rider's procedure in place of its
    /// own package and the rider is where the horse is
    /// ([`AiActor::mount`]). This follows from the package each tick; a
    /// save keeps only a script's move ([`Ai::unseat`]).
    pub fn set_horse(&mut self, rider: GlobalFormId, horse: Option<GlobalFormId>) {
        if let Some(a) = self.actors.iter_mut().find(|a| a.reference == rider) {
            a.horse = horse.filter(|&h| h != rider);
        }
    }

    /// A script moved `reference`: it and its rider, or its horse, part
    /// until the rider's package changes, whether it was on the horse at
    /// that moment or not.
    pub fn unseat(&mut self, reference: GlobalFormId) {
        for a in &mut self.actors {
            if a.horse.is_none() || (a.reference != reference && a.horse != Some(reference)) {
                continue;
            }
            if a.choice.as_ref().is_some_and(|c| c.allow.ride) {
                a.unseated = a.package().map(|p| p.id);
            }
            if a.mounted {
                // Where it was put is where it stays.
                a.mounted = false;
                a.halt();
            }
        }
    }

    /// Who is on a horse this tick.
    fn seat_riders(&mut self, mut collision: Option<&mut CollisionWorld>) {
        for a in &mut self.actors {
            a.ridden = false;
        }
        for i in 0..self.actors.len() {
            let Some(horse) = self.actors[i].horse else {
                continue;
            };
            let h = self.actors.iter().position(|a| a.reference == horse);
            let a = &self.actors[i];
            let package = a.package().map(|p| p.id);
            let asks = a.choice.as_ref().is_some_and(|c| c.allow.ride);
            let unseated = a.unseated.filter(|&p| Some(p) == package);
            let on = asks
                && unseated.is_none()
                && a.free_to_ride()
                && !a.ridden
                && h.is_some_and(|h| {
                    let h = &self.actors[h];
                    h.free_to_ride() && !h.ridden && !h.mounted
                });
            let was = a.mounted;
            self.actors[i].unseated = unseated;
            self.actors[i].mounted = on;
            let Some(h) = h else {
                if was {
                    self.actors[i].halt();
                }
                continue;
            };
            let Ok([a, h]) = self.actors.get_disjoint_mut([i, h]) else {
                continue;
            };
            if on {
                h.ridden = true;
                // Ridden off its marker: it holds none, nor goes back to
                // the one it was on when the rider gets off. Each tick,
                // for a save's memory it takes while ridden.
                if h.using.is_some() || h.procedure.as_ref().and_then(Procedure::seat).is_some() {
                    leave_marker(h, &mut self.furniture);
                }
                if !was {
                    a.halt();
                    a.pose = None;
                    if a.using.take().is_some() {
                        self.furniture.release(a.reference);
                    }
                    // Its capsule would stand in the horse's way.
                    if let Some(w) = collision.as_deref_mut() {
                        w.remove_actor(a.reference.0);
                    }
                    h.rein = None;
                }
                if h.rein != package {
                    h.rein = package;
                    h.halt();
                }
                a.body = Body::Kinematic(h.feet());
                a.yaw = h.yaw;
            } else if was && !a.riding && !a.flying {
                // Off on the horse's left (TODO(unverified): the side).
                let left = Vec3::new(-h.yaw.sin(), h.yaw.cos(), 0.0);
                let at = h.feet() + left * (h.capsule.radius + a.capsule.radius);
                a.body = Body::Kinematic(at);
                a.blend = h.blend.clone();
                a.halt();
            }
        }
        // A horse no longer ridden, however its rider got off (or went):
        // the walk it did for the rider ends.
        for h in &mut self.actors {
            if !h.ridden && h.rein.take().is_some() {
                h.halt();
            }
        }
    }

    /// Puts an actor on a vehicle at `feet` facing `yaw`, radians
    /// counter-clockwise from +x (`Some`, told each frame), or lets it off
    /// (`None`). A riding actor neither walks nor falls; its package is
    /// still chosen. Off, it walks on from where it was last put.
    pub fn ride(&mut self, reference: GlobalFormId, at: Option<(Vec3, f32)>) {
        let Some(a) = self.actors.iter_mut().find(|a| a.reference == reference) else {
            return;
        };
        let Some((feet, yaw)) = at.filter(|(f, y)| f.is_finite() && y.is_finite()) else {
            if a.riding {
                a.riding = false;
                a.evaluate_in = 0.0;
            }
            return;
        };
        if !a.riding {
            a.riding = true;
            a.mover = None;
            a.search = None;
            a.status = MoveStatus::Idle;
            if a.using.take().is_some() {
                a.pose = None;
                self.furniture.release(reference);
            }
        }
        a.body = Body::Kinematic(feet);
        a.yaw = yaw;
    }

    /// Hands an actor's body to the game's flight ([`Ai::fly`]), or takes
    /// it back: a flying actor is not ticked (its walk and its capsule
    /// wait; its package is still chosen, and says what it asks of a
    /// flier, [`AiActor::flight_wish`]), and where it stands is what
    /// [`Ai::fly`] puts. Taken back, it walks on from where it landed.
    pub fn set_flying(&mut self, reference: GlobalFormId, on: bool) {
        if let Some(a) = self.actors.iter_mut().find(|a| a.reference == reference) {
            if on && !a.flying {
                // Off its walk, and off the collision's capsule.
                a.mover = None;
                a.search = None;
                a.status = MoveStatus::Idle;
                a.body = Body::Kinematic(a.body.feet());
            }
            a.flying = on;
            a.hovering &= on;
        }
    }

    /// The game flies `reference` ([`Ai::set_flying`]) and says whether
    /// it hangs where its package's hover asks: there it is as good as
    /// stood at its place, for a scene that waits and for an act.
    pub fn set_hovering(&mut self, reference: GlobalFormId, on: bool) {
        if let Some(a) = self.actors.iter_mut().find(|a| a.reference == reference) {
            a.hovering = on && a.flying && matches!(a.wish, Some(Wish::Hover { .. }));
        }
    }

    pub fn is_flying(&self, reference: GlobalFormId) -> bool {
        self.actor(reference).is_some_and(|a| a.flying)
    }

    /// The `Patrol` that `reference` runs was flown to its end by the game
    /// ([`Ai::set_flying`]): it is over, is not flown from its start again,
    /// and saves keep that with its procedure. One still in the air asks
    /// to circle there.
    pub fn end_patrol(&mut self, reference: GlobalFormId) {
        if let Some(a) = self.actors.iter_mut().find(|a| a.reference == reference)
            && let Some(p) = a.procedure.as_mut()
            && p.kind == ProcedureKind::Patrol
        {
            p.phase = Phase::Standing;
            p.patrol = Some(crate::procedure::Patrol {
                trail: Vec::new(),
                back: false,
            });
            p.tries = 0;
            a.wish = match a.wish {
                Some(Wish::Patrol { start, .. }) if a.flying => {
                    Some(Wish::Patrol { start, over: true })
                }
                _ => None,
            };
        }
    }

    /// Puts a flying actor (see [`Ai::set_flying`]) at `feet` facing
    /// `yaw`, radians counter-clockwise from +x. Does nothing for one that
    /// is not flying.
    pub fn fly(&mut self, reference: GlobalFormId, feet: Vec3, yaw: f32) {
        if let Some(a) = self.actors.iter_mut().find(|a| a.reference == reference)
            && a.flying
            && feet.is_finite()
            && yaw.is_finite()
        {
            a.body = Body::Kinematic(feet);
            a.yaw = yaw;
        }
    }

    /// The actor `reference` talks with the player (`Some(heading)`: its
    /// package and walk wait, it stands and turns to face `heading`, the
    /// direction of the player, radians as `atan2(y, x)`) or goes back to
    /// what it was doing (`None`: its package is looked at again at the
    /// next tick). One on furniture keeps its pose and does not turn.
    pub fn talk(&mut self, reference: GlobalFormId, heading: Option<f32>) {
        if let Some(a) = self.actors.iter_mut().find(|a| a.reference == reference) {
            if heading.is_none() && a.talking.is_some() {
                a.evaluate_in = 0.0;
            }
            if heading.is_some() && a.talking.is_none() {
                a.mover = None;
                a.search = None;
                a.status = MoveStatus::Idle;
            }
            a.talking = heading;
        }
    }

    /// A scene gives an actor a package (`Some`) or takes it away
    /// (`None`): while it is given it is the first package of the actor,
    /// at any time of the day, chosen when its conditions pass. It
    /// replaces the one given before. The same package given again (its
    /// aliases hold something else) starts its procedure anew with no
    /// package events. Returns false when the actor is not run by the AI.
    pub fn set_scene_package(&mut self, reference: GlobalFormId, package: Option<Package>) -> bool {
        let Some(a) = self.actors.iter_mut().find(|a| a.reference == reference) else {
            return false;
        };
        let again = package
            .as_ref()
            .is_some_and(|p| a.scene_package && p.id == a.packages[0].id);
        a.rebound = again && a.current == Some(0);
        if a.scene_package && !again {
            let gone = a.packages.remove(0);
            // What ran moves up with the list; the scene's own was first.
            // When the scene's own ran, its end is told at the next look.
            if a.current == Some(0) {
                a.ended = Some(gone.id);
            }
            a.current = a.current.and_then(|c| c.checked_sub(1));
            a.scene_package = false;
        }
        if let Some(mut p) = package {
            p.schedule = PackageSchedule {
                month: -1,
                day_of_week: -1,
                date: 0,
                hour: -1,
                minute: -1,
                unused: [0; 3],
                duration: 0,
            };
            if again {
                a.packages[0] = p;
            } else {
                a.packages.insert(0, p);
                a.current = a.current.map(|c| c + 1);
                a.scene_package = true;
            }
        }
        a.evaluate_in = 0.0;
        true
    }

    /// The packages `reference`'s quest aliases give it, in the order
    /// they are tried: above its own, below a scene's. They replace the
    /// ones given before. Returns false when the actor is not run by the
    /// AI.
    pub fn set_alias_packages(&mut self, reference: GlobalFormId, packages: Vec<Package>) -> bool {
        let Some(a) = self.actors.iter_mut().find(|a| a.reference == reference) else {
            return false;
        };
        let start = usize::from(a.scene_package);
        let old = start..start + a.alias_packages;
        if a.packages[old.clone()] == packages[..] {
            return true;
        }
        let running = a.current.and_then(|c| a.packages.get(c)).cloned();
        a.alias_packages = packages.len();
        a.packages.splice(old, packages);
        // What runs goes on when it is still in the list as it was.
        a.current = running
            .as_ref()
            .and_then(|r| a.packages.iter().position(|p| p == r));
        if a.current.is_none()
            && let Some(gone) = running
        {
            a.ended = Some(gone.id);
        }
        a.evaluate_in = 0.0;
        true
    }

    /// The package a scene gave `reference` ([`Ai::set_scene_package`]).
    pub fn scene_package(&self, reference: GlobalFormId) -> Option<GlobalFormId> {
        let a = self.actor(reference)?;
        a.scene_package.then(|| a.packages[0].id)
    }

    /// What `reference` does while the package a scene gave it is the one
    /// it runs: `None` when it has no scene package, when the package was
    /// given and not looked at yet (what it does is still the old
    /// package's), or when its conditions fail and another package runs.
    pub fn scene_package_activity(&self, reference: GlobalFormId) -> Option<Activity> {
        let a = self.actor(reference)?;
        // Given again and not looked at yet: what it does is the old one's.
        if !a.scene_package || a.current != Some(0) || a.rebound {
            return None;
        }
        // A hover is a flier's walk: arrived once it hangs there, and with
        // a shout to give there, once it has given it.
        if a.flying && a.combat.is_none() && matches!(a.wish, Some(Wish::Hover { .. })) {
            let there = if a.greets {
                a.greeted || a.finished
            } else {
                a.hovering
            };
            let activity = if there {
                Activity::Standing
            } else {
                Activity::Going
            };
            return a.procedure.as_ref().map(|_| activity);
        }
        // One that greets is on its way until it has, and one with an act
        // until that is done. A fight or a flight puts an act off for
        // good as far as a scene can tell: it does not wait for one.
        let off = (a.combat.is_some() || a.flying) && a.package().is_some_and(|p| p.act.is_some());
        if a.greets && !a.finished && !a.greeted && !off {
            return a.procedure.as_ref().map(|_| Activity::Going);
        }
        a.activity()
    }

    /// The greeting `reference`'s package still owes the player.
    pub fn greet_pending(&self, reference: GlobalFormId) -> Option<&Arc<Greet>> {
        let a = self.actor(reference)?;
        let pending = a.greets && !a.finished && !a.greeted && !a.rebound;
        a.package()?.greet.as_ref().filter(|_| pending)
    }

    /// The act `reference`'s package still owes, with the package.
    pub fn act_pending(&self, reference: GlobalFormId) -> Option<(GlobalFormId, Act)> {
        self.actor(reference)?.act_pending()
    }

    /// Those that stand at their place turned to what their act is aimed
    /// at, ready for the game to do it: the actor, its package, the act
    /// and where its target is.
    pub fn ready_acts(&self) -> impl Iterator<Item = (GlobalFormId, GlobalFormId, Act, Vec3)> {
        self.actors.iter().filter_map(|a| {
            let (package, act) = a.act_pending()?;
            let at = a.target.filter(|t| t.is_finite())?;
            // A flier with a hover is there when it hangs over its place.
            let hovers = a.flying && matches!(a.wish, Some(Wish::Hover { .. }));
            let there = if hovers {
                a.hovering
            } else {
                a.activity() == Some(Activity::Standing) && !a.short_of_place()
            };
            // The flying trees' shout only turns the head to the target
            // (`JustHeadtrack`, CK wiki "Shout (Procedure)"): it does not
            // wait for the body, which the game turns all the same.
            let turned = hovers || faces(a.yaw, a.feet(), at);
            let free = a.combat.is_none() && a.talking.is_none();
            (there && turned && free).then_some((a.reference, package, act, at))
        })
    }

    /// `reference` has done its act: its package is done at its next
    /// tick. It stays where the act left it.
    pub fn acted(&mut self, reference: GlobalFormId) {
        if let Some(a) = self.actors.iter_mut().find(|a| a.reference == reference) {
            a.greeted = a.greets;
        }
    }

    /// `reference` has said its greeting and the player has left the
    /// talk: its package is done at its next tick. It goes back to what
    /// its package has it do.
    pub fn greeted(&mut self, reference: GlobalFormId) {
        if let Some(a) = self.actors.iter_mut().find(|a| a.reference == reference) {
            a.greeted = a.greets;
        }
        self.walk_back(reference);
    }

    /// `reference` was walked off by the game ([`Ai::detour`]): its
    /// procedure starts over, from where it now is. A procedure that had
    /// arrived would else leave it there. One still on its furniture has
    /// not walked, and stays on it.
    pub fn walk_back(&mut self, reference: GlobalFormId) {
        if let Some(a) = self.actors.iter_mut().find(|a| a.reference == reference) {
            end_detour(a, &mut self.furniture);
            if a.using.is_some() {
                return;
            }
            a.halt();
            a.procedure = a.procedure.as_ref().map(|p| Procedure::new(p.kind.clone()));
        }
    }

    /// Whether `reference` is talking with the player ([`Ai::talk`]).
    pub fn is_talking(&self, reference: GlobalFormId) -> bool {
        self.actor(reference).is_some_and(|a| a.talking.is_some())
    }

    /// Whether the game holds `reference` ([`Ai::hold`]).
    pub fn is_held(&self, reference: GlobalFormId) -> bool {
        self.actor(reference).is_some_and(|a| a.held)
    }

    /// Moves an actor (a script `MoveTo`, a teleport). A rider takes its
    /// horse along; a script's move parts them first ([`Ai::unseat`]).
    pub fn teleport(&mut self, reference: GlobalFormId, feet: Vec3) {
        let horse = self.actor(reference).and_then(AiActor::mount);
        self.put_at(reference, feet);
        if let Some(horse) = horse {
            self.put_at(horse, feet);
        }
    }

    fn put_at(&mut self, reference: GlobalFormId, feet: Vec3) {
        if let Some(a) = self.actors.iter_mut().find(|a| a.reference == reference) {
            a.body = Body::Kinematic(feet);
            a.mover = None;
            a.search = None;
            a.status = MoveStatus::Idle;
            // Off any furniture: the procedure looks again. Its phase
            // tells too: one restored from a save and not ticked yet is
            // on its marker before the actor is.
            let on_marker = |p: &Procedure| matches!(p.phase, Phase::Using { .. });
            if a.using.is_some() || a.procedure.as_ref().is_some_and(on_marker) {
                leave_marker(a, &mut self.furniture);
            }
            if let Some(m) = a.memory.as_mut()
                && on_marker(&m.procedure)
            {
                m.procedure = Procedure::new(m.procedure.kind.clone());
            }
            // One that stands short of its place (at the door on the way
            // to it), or waits to ask for its way again, looks at once
            // from where it is now.
            let waits = |p: &Procedure| goes_to_place(p) && matches!(p.phase, Phase::Idle { .. });
            if !a.finished && (a.procedure.as_ref()).is_some_and(|p| stands_to_go(p) || waits(p)) {
                a.procedure = a.procedure.as_ref().map(|p| Procedure::new(p.kind.clone()));
            }
        }
    }

    /// Moves an actor by `delta` (horizontal) at its next tick, on top of
    /// its walk, without changing what it does: an animation's root motion
    /// (an attack's lunge). Its capsule stops at what it hits; one off the
    /// collision world stays on the navmesh.
    pub fn shove(&mut self, reference: GlobalFormId, delta: Vec3) {
        if let Some(a) = self.actors.iter_mut().find(|a| a.reference == reference) {
            a.shove += Vec3::new(delta.x, delta.y, 0.0);
        }
    }

    /// Tells the AI how fast the animation moves an actor along its
    /// facing (units per second; the root motion of the clips its graph
    /// plays, `Animator::pace` in `sky-game`): while told, the actor
    /// walks at that speed instead of its gait's, so its feet stay on the
    /// ground, within [`PACE_SLACK`] of the gait's speed. `None` goes
    /// back to the gait. The pace lapses
    /// [`PACE_TTL`] seconds after it was last told, so an actor whose
    /// animator is gone is not left at a stale speed.
    pub fn set_pace(&mut self, reference: GlobalFormId, pace: Option<f32>) {
        if let Some(a) = self.actors.iter_mut().find(|a| a.reference == reference) {
            a.pace = pace
                .filter(|p| p.is_finite())
                .map(|p| (p.clamp(0.0, MAX_PACE), 0.0));
        }
    }

    /// Scales the speed `reference` walks and runs at (its `SpeedMult`
    /// and what it wears), until told again. Kept within 0 to
    /// [`sky_physics::player::MAX_SPEED_SCALE`]; not a number counts
    /// as 1.
    pub fn set_speed_mult(&mut self, reference: GlobalFormId, mult: f32) {
        if let Some(a) = self.actors.iter_mut().find(|a| a.reference == reference) {
            a.speed_mult = if mult.is_finite() {
                mult.clamp(0.0, sky_physics::player::MAX_SPEED_SCALE)
            } else {
                1.0
            };
        }
    }

    /// Pushes an actor with `velocity` (game units per second): one moved
    /// through the collision world slides and falls
    /// ([`sky_physics::Player::knock`]); one on the navmesh only is put
    /// where the slide would end.
    pub fn knock(&mut self, reference: GlobalFormId, velocity: Vec3) {
        let Some(a) = self.actors.iter_mut().find(|a| a.reference == reference) else {
            return;
        };
        match &mut a.body {
            Body::Physics(p) => p.knock(velocity),
            Body::Kinematic(at) => {
                let speed = velocity.truncate().length();
                let slide = speed * speed / (2.0 * sky_physics::player::KNOCK_FRICTION);
                let to = *at + (velocity.truncate().normalize_or_zero() * slide).extend(0.0);
                a.body = Body::Kinematic(to);
            }
        }
        a.mover = None;
    }

    /// Whether a push still moves `reference`.
    pub fn is_knocked(&self, reference: GlobalFormId) -> bool {
        self.actor(reference)
            .is_some_and(|a| matches!(&a.body, Body::Physics(p) if p.knocked()))
    }

    /// Turns an actor to face `yaw` at once (a paired animation lines
    /// the two actors up).
    pub fn set_yaw(&mut self, reference: GlobalFormId, yaw: f32) {
        if let Some(a) = self.actors.iter_mut().find(|a| a.reference == reference) {
            a.yaw = yaw;
        }
    }

    /// Who landed in the last tick, and from how high (game units).
    pub fn falls(&self) -> &[(GlobalFormId, f32)] {
        &self.falls
    }

    /// One frame. See the module docs.
    pub fn tick(&mut self, mut f: Frame<'_>, host: &mut dyn AiHost) -> (Vec<AiEvent>, TickStats) {
        let t0 = Instant::now();
        self.frame += 1;
        let mut events = Vec::new();
        let mut stats = TickStats {
            actors: self.actors.len(),
            ..TickStats::default()
        };
        let mut budget = PathBudget {
            searches: self.config.paths_per_tick,
            nodes: self.config.path_nodes_per_tick,
        };
        self.seat_riders(f.collision.as_deref_mut());
        let n = self.actors.len();
        // Where the actors near the player stand, for steering around one
        // another.
        let mut crowd: Vec<(GlobalFormId, Vec2, f32)> = self
            .actors
            .iter()
            .filter(|a| !a.mounted && a.feet().distance(f.player) <= self.config.full_radius)
            .filter(|a| a.hull.is_none())
            .map(|a| (a.reference, a.feet().truncate(), a.capsule.radius))
            .collect();
        for a in &self.actors {
            if let Some(h) = &a.hull
                && !a.mounted
                && a.feet().distance(f.player) <= self.config.full_radius
            {
                let discs = h.discs(a.feet(), a.yaw());
                crowd.extend(discs.map(|(at, r)| (a.reference, at, r)));
            }
        }
        // The player, when it walks in the collision world.
        if let Some(w) = f.collision.as_deref()
            && let (Some(at), Some(r)) = (w.actor_feet(PLAYER), w.actor_radius(PLAYER))
        {
            crowd.push((GlobalFormId(u64::MAX), at.truncate(), r));
        }
        // Start where the last frame stopped, so a spent budget does not
        // always starve the same actors.
        let turn = (self.frame as usize).wrapping_mul(7);
        let first = self.resume.take().unwrap_or(turn) % n.max(1);
        for k in 0..n {
            let idx = (first + k) % n;
            let cfg = self.config;
            let Some(a) = self.actors.get_mut(idx) else {
                continue;
            };
            if a.held {
                a.pending = 0.0;
                continue;
            }
            // A ridden horse is walked at its rider's turn.
            if a.flying || a.riding || a.ridden {
                // The game steers it; only its package is still chosen,
                // for what it asks of a flier.
                a.pending = 0.0;
                if a.riding {
                    a.blend.update(0.0, f.dt);
                }
                evaluate_package(
                    a,
                    &f.time,
                    f.dt,
                    &self.config,
                    host,
                    &mut events,
                    &mut self.furniture,
                );
                // What its act is aimed at, from up there.
                if let Some((_, act)) = a.act_pending() {
                    a.target = resolve_target(a, act.target, host);
                }
                // A patrol flown to its end is done up there
                // ([`Ai::end_patrol`]), and so is an act once done.
                let over = (a.procedure.as_ref())
                    .is_some_and(|p| p.kind == ProcedureKind::Patrol && p.patrol_over());
                if a.flying
                    && (a.greeted || over && a.done_now())
                    && !a.finished
                    && let Some(package) = a.package().map(|p| p.id)
                {
                    a.finished = true;
                    events.push(AiEvent::End {
                        actor: a.reference,
                        package,
                    });
                }
                continue;
            }
            // Restrained on furniture: held there as it is, its package
            // still chosen. On its feet it is ticked, ordered to stand.
            let restrained = self.restrained.contains(&a.reference);
            if restrained && a.using.is_some() {
                a.pending = 0.0;
                a.blend.update(0.0, f.dt);
                evaluate_package(
                    a,
                    &f.time,
                    f.dt,
                    &self.config,
                    host,
                    &mut events,
                    &mut self.furniture,
                );
                continue;
            }
            if let Some(heading) = a.talking.filter(|_| !a.mounted && !restrained) {
                // Stands (the walk clips wind down) and turns to the
                // player; the package waits.
                a.pending = 0.0;
                a.blend.update(0.0, f.dt);
                if a.using.is_none() {
                    let rate = a.movement().turn.standing_walk;
                    a.yaw = turn_toward(a.yaw, heading, rate, f.dt);
                }
                continue;
            }
            a.pending += f.dt;
            let near = a.feet().distance(f.player) <= cfg.full_radius;
            let due = near
                || a.owed
                || (self.frame + idx as u64).is_multiple_of(u64::from(cfg.far_every.max(1)));
            if !due || t0.elapsed() >= cfg.budget {
                // One passed over would walk on the spot until a turn of
                // its own came with time left.
                if due {
                    a.owed = true;
                    self.resume.get_or_insert(idx);
                }
                stats.deferred += 1;
                continue;
            }
            a.owed = false;
            let dt = std::mem::take(&mut a.pending).min(1.0);
            if near {
                stats.full += 1;
            } else {
                stats.far += 1;
            }
            let horse = a.mount();
            let horse = horse.and_then(|h| self.actors.iter().position(|a| a.reference == h));
            let mut world = Tick {
                f: &mut f,
                dt,
                near,
                cfg: &cfg,
                budget: &mut budget,
                host,
                events: &mut events,
                stats: &mut stats,
                furniture: &mut self.furniture,
                crowd: if near { &crowd } else { &[] },
                restrained,
            };
            match horse.and_then(|h| self.actors.get_disjoint_mut([idx, h]).ok()) {
                Some([rider, horse]) => {
                    world.restrained |= self.restrained.contains(&horse.reference);
                    tick_mounted(rider, horse, &mut world)
                }
                None => tick_actor(&mut self.actors[idx], &mut world),
            }
            let a = &mut self.actors[idx];
            // Once each time the package's procedure gets done.
            if !a.finished
                && a.done_now()
                && let Some(package) = a.package().map(|p| p.id)
            {
                a.finished = true;
                if a.activates()
                    && let Some(target) = a.target_ref
                {
                    events.push(AiEvent::Activate {
                        actor: a.reference,
                        target,
                    });
                    if let Some(p) = a.procedure.as_mut() {
                        p.tries = 1;
                    }
                }
                events.push(AiEvent::End {
                    actor: a.reference,
                    package,
                });
            }
        }
        if let Some(w) = f.collision.as_deref_mut() {
            for a in &mut self.actors {
                let key = a.reference.0;
                w.turn_actor(key, a.yaw());
                a.hull = w.actor_hull(key).cloned();
            }
        }
        self.falls.clear();
        for a in &mut self.actors {
            // A race that flies falls from nothing.
            if let Body::Physics(p) = &mut a.body
                && let Some(height) = p.take_fall()
                && a.modes.flight.is_none()
            {
                self.falls.push((a.reference, height));
            }
        }
        stats.time = t0.elapsed();
        (events, stats)
    }
}

/// Whether the procedure is one that takes the actor to the package's
/// place and is then done.
fn goes_to_place(p: &Procedure) -> bool {
    matches!(p.kind, ProcedureKind::Travel | ProcedureKind::Escort)
}

/// Such a one, standing.
fn stands_to_go(p: &Procedure) -> bool {
    goes_to_place(p) && p.phase == Phase::Standing
}

/// What path searching may still do this frame.
#[derive(Debug, Clone, Copy)]
struct PathBudget {
    /// New searches.
    searches: usize,
    /// Triangle expansions.
    nodes: usize,
}

/// A goal off the navmesh nearer than this is walked to straight.
const STRAIGHT_REACH: f32 = 512.0;

/// Seconds after a search beyond the loaded mesh that found no way before
/// the actor's next: each goes over the whole mesh it reaches, and one that
/// follows asks again at once. TODO(unverified): the port's own.
const FAR_REST: f32 = 1.0;

/// What rests: the goal whose far search failed and the seconds left of
/// [`FAR_REST`]. A walk to somewhere else is searched at once.
#[derive(Debug, Default, Clone, Copy)]
struct FarRest {
    goal: Vec3,
    left: f32,
}

impl FarRest {
    /// A goal within [`STRAIGHT_REACH`] of the failed one is that walk
    /// still (one who is followed moves on a little).
    fn holds(&self, goal: Vec3) -> bool {
        self.left > 0.0 && self.goal.distance(goal) < STRAIGHT_REACH
    }
}

/// Runs the actor's path search to `goal` for what is left of the
/// frame's budget, beginning one when none is under way: `None` while it
/// needs more frames (or no budget is left).
fn run_search(
    search: &mut Option<PathSearch>,
    nav: &NavWorld,
    (feet, goal, stuck): (Vec3, Vec3, bool),
    // Whether a goal off the loaded mesh may be walked toward, and the
    // rest set when such a search finds no way.
    (elsewhere, rest): (bool, &mut FarRest),
    cfg: &AiConfig,
    budget: &mut PathBudget,
    stats: &mut TickStats,
) -> Option<Result<Path, PathError>> {
    if budget.nodes == 0 {
        return None;
    }
    if search.is_none() {
        if budget.searches == 0 {
            return None;
        }
        budget.searches -= 1;
        let begun = match nav.begin_path(feet, goal) {
            // Far off what is loaded: as far toward it as the mesh leads.
            Err(PathError::NoGoal)
                if !elsewhere
                    && !rest.holds(goal)
                    && feet.truncate().distance(goal.truncate()) >= STRAIGHT_REACH =>
            {
                nav.begin_path_toward(feet, goal)
            }
            other => other,
        };
        match begun {
            Ok(mut s) => {
                if stuck {
                    s.keep_to_the_middle();
                }
                *search = Some(s);
            }
            Err(e) => return Some(Err(e)),
        }
    }
    let s = search.as_mut()?;
    let before = s.work();
    let r = nav.continue_path(s, cfg.path_limits, budget.nodes);
    let spent = s.work().saturating_sub(before);
    budget.nodes = budget.nodes.saturating_sub(spent.max(1));
    stats.path_nodes += spent;
    if r.is_some() {
        if matches!(r, Some(Err(_))) && s.is_toward() {
            *rest = FarRest {
                goal,
                left: FAR_REST,
            };
        }
        *search = None;
    }
    r
}

/// The direction a walker heading along `wish` (unit) from `me` takes
/// to keep clear of the others of `crowd` (see [`AVOID_MARGIN`]): away
/// from those close, and to the side of those ahead.
/// TODO(unverified): the original's avoidance is not documented.
pub fn avoid(
    me: GlobalFormId,
    at: Vec2,
    radius: f32,
    wish: Vec2,
    crowd: &[(GlobalFormId, Vec2, f32)],
) -> Vec2 {
    let mut push = Vec2::ZERO;
    for &(other, p, r) in crowd {
        if other == me {
            continue;
        }
        let range = radius + r + AVOID_MARGIN;
        let d = at - p;
        let dist = d.length();
        if dist >= range || dist < 1e-3 {
            continue;
        }
        let w = 1.0 - dist / range;
        let away = d / dist;
        // How much the other stands in the way.
        let ahead = (-away).dot(wish);
        if ahead > 0.2 {
            let side = Vec2::new(-wish.y, wish.x);
            let side = if side.dot(away) >= 0.0 { side } else { -side };
            push += side * (w * ahead * 1.5);
        }
        push += away * (w * 0.5);
    }
    if push == Vec2::ZERO {
        return wish;
    }
    // Never turn back: keep some of the way forward.
    let out = (wish + push).normalize_or(wish);
    if out.dot(wish) < 0.0 {
        (out - wish * out.dot(wish)).normalize_or(wish)
    } else {
        out
    }
}

/// Takes `a` off the marker it holds or heads for: its procedure starts
/// again.
fn leave_marker(a: &mut AiActor, furniture: &mut FurnitureSet) {
    a.using = None;
    a.pose = None;
    furniture.release(a.reference);
    if let Some(p) = a.procedure.as_mut() {
        *p = Procedure::new(p.kind.clone());
    }
}

/// Ends the walk [`Ai::detour`] asked for, if one is on. A procedure
/// that holds a marker the actor is not on (it left it for the walk)
/// starts over: going on would put the actor back on it at once.
fn end_detour(a: &mut AiActor, furniture: &mut FurnitureSet) {
    if a.detour.take().is_none() {
        return;
    }
    a.halt();
    let on_marker = |p: &Procedure| matches!(p.phase, Phase::Using { .. });
    if a.using.is_none() && a.procedure.as_ref().is_some_and(on_marker) {
        leave_marker(a, furniture);
    }
}

/// The heading from `at` to `to` on the ground plane, if they are apart.
fn bearing(at: Vec3, to: Vec3) -> Option<f32> {
    let d = (to - at).truncate();
    (d.length_squared() > 1.0).then(|| d.y.atan2(d.x))
}

/// Whether one at `at` with heading `yaw` looks at `to`, within
/// [`ACT_AIM`].
fn faces(yaw: f32, at: Vec3, to: Vec3) -> bool {
    let turn = |h: f32| (h - yaw + PI).rem_euclid(TAU) - PI;
    bearing(at, to).is_none_or(|h| turn(h).abs() <= ACT_AIM)
}

/// Takes back what `a` was doing in a save (see [`ActorMemory`]): its
/// heading, random generator and next evaluation, and the furniture
/// marker its procedure holds or heads for (when still free).
fn resume(a: &mut AiActor, m: &ActorMemory, furniture: &mut FurnitureSet) {
    if m.yaw.is_finite() {
        a.yaw = m.yaw;
    }
    a.rng = Rng::new(m.rng);
    a.unseated = m.unseated.then_some(m.package);
    if m.evaluate_in.is_finite() && m.evaluate_in > 0.0 {
        a.evaluate_in = m.evaluate_in;
    }
    if let Some(seat) = m.procedure.seat()
        && furniture.reserve(seat, a.reference)
        && let Some(side) = m.side
    {
        // A side the marker does not allow (another build's data) is left.
        furniture.set_side(seat, a.reference, side);
    }
}

/// What the package the actor runs asks of a flier, when its race flies:
/// `Orbit` circles the package's place, `Hover` hangs over it, and a
/// package that sits (a dragon's perch) or uses an idle marker lands
/// there; every other procedure is on foot (`None`).
fn wish_of(a: &AiActor) -> Option<Wish> {
    a.modes.flight?;
    let kind = &a.procedure.as_ref()?.kind;
    let centre = a.centre.filter(|c| c.is_finite()).unwrap_or(a.feet());
    let radius = a
        .choice
        .as_ref()
        .and_then(|c| c.location)
        .map_or(0.0, |l| l.radius);
    match kind {
        ProcedureKind::Other(n) if n.eq_ignore_ascii_case("orbit") => {
            Some(Wish::Orbit { centre, radius })
        }
        ProcedureKind::Other(n) if n.eq_ignore_ascii_case("hover") => {
            let height = a.choice.as_ref().and_then(|c| c.allow.hover_height);
            Some(Wish::Hover { at: centre, height })
        }
        ProcedureKind::Sit | ProcedureKind::UseIdleMarker => Some(Wish::Perch {
            at: centre,
            on: a.place_ref,
        }),
        // One flown to its end circles there: still asked while in the air.
        ProcedureKind::Patrol => {
            let over = a.procedure.as_ref()?.patrol_over();
            let start = a.place_ref.filter(|_| !over || a.flying)?;
            Some(Wish::Patrol { start, over })
        }
        _ => None,
    }
}

/// Chooses the package (every [`AiConfig::evaluate_every`] seconds): a
/// change ends the old one and starts the new, and an actor that took a
/// save's memory goes on with it. Then what the package asks of a flier
/// is read ([`AiActor::flight_wish`]).
#[allow(clippy::too_many_arguments)]
fn evaluate_package(
    a: &mut AiActor,
    time: &GameTime,
    dt: f32,
    cfg: &AiConfig,
    host: &mut dyn AiHost,
    events: &mut Vec<AiEvent>,
    furniture: &mut FurnitureSet,
) {
    a.evaluate_in -= dt;
    if a.evaluate_in <= 0.0 {
        a.evaluate_in += cfg.evaluate_every.max(0.05);
        if a.evaluate_in <= 0.0 {
            a.evaluate_in = cfg.evaluate_every.max(0.05);
        }
        let actor = a.reference;
        let ended = a.ended.take();
        // A package taken away ends with its change unless its end is one
        // the procedure tells ([`Procedure::finished`]).
        let ends_here = !a.finished && (a.greeted || a.finished_now().is_none());
        if let Some(package) = ended {
            if ends_here {
                events.push(AiEvent::End { actor, package });
            }
            events.push(AiEvent::Change { actor, package });
        }
        let next = select(&a.packages, time, |p| host.conditions_pass(actor, p));
        // What it was doing in a save goes on when its package is still
        // the one chosen.
        let next_id = next.and_then(|i| a.packages.get(i)).map(|p| p.id);
        let saved = a.memory.take();
        // What it was told to use, whichever package it gets.
        let saved_order = saved.as_ref().map(|m| m.procedure.ordered);
        let memory = saved.filter(|m| Some(m.package) == next_id);
        let told = memory.as_ref().is_some_and(|m| m.told);
        let rebound = std::mem::take(&mut a.rebound) && next == a.current;
        // One taken away stops even when nothing takes its place.
        if next != a.current || ended.is_some() || memory.is_some() || rebound {
            let old = a.current.and_then(|i| a.packages.get(i)).map(|p| p.id);
            if next != a.current
                && let Some(old) = old
            {
                if ends_here {
                    events.push(AiEvent::End {
                        actor,
                        package: old,
                    });
                }
                events.push(AiEvent::Change {
                    actor,
                    package: old,
                });
            }
            if next != a.current {
                a.stats.package_changes += 1;
            }
            a.current = next;
            a.mover = None;
            a.search = None;
            a.status = MoveStatus::Idle;
            // What it was told to use is not the package's to forget.
            let ordered =
                saved_order.unwrap_or_else(|| a.procedure.as_ref().and_then(|p| p.ordered));
            a.procedure = None;
            a.choice = None;
            a.greeted = false;
            a.greets = false;
            a.hovering = false;
            // One on its marker keeps it while the package is chosen:
            // the new one may sit there too, and if it does not, the
            // tick lets go as it gets up.
            if a.using.is_none() {
                furniture.release(actor);
            }
            if let Some(p) = next.and_then(|i| a.packages.get(i)) {
                a.greets = p.greet.is_some() || p.act.is_some();
                let seed = match &memory {
                    Some(m) => m.seed,
                    None if rebound => a.seed,
                    None => {
                        events.push(AiEvent::Start {
                            actor,
                            package: p.id,
                        });
                        a.rng.next_u64() as u32
                    }
                };
                a.seed = seed;
                let mut pass = |conds: &[Cond]| host.branch_conditions_pass(actor, p.id, conds);
                // A load asks the branches as the run did: a `Random` one
                // keeps its child, and with none able to run what ran
                // goes on.
                let ran = memory
                    .as_ref()
                    .and_then(|m| p.saved_choice(m.branch, &m.procedure.kind));
                let choice = match &ran {
                    Some(ran) => p
                        .resolve_again(&mut pass, seed, ran)
                        .unwrap_or_else(|| ran.clone()),
                    None => p.resolve(&mut pass, seed),
                };
                let turned = ran.is_some_and(|ran| turns(&ran, &choice));
                a.procedure = Some(match memory {
                    Some(mut m) if m.procedure.kind == choice.procedure && !turned => {
                        resume(a, &m, furniture);
                        // It sits down again on what it sat on in the
                        // save: the same sitting, already activated.
                        if let (Phase::Using { .. }, Some(o)) =
                            (m.procedure.phase, m.procedure.ordered.as_mut())
                        {
                            o.sat = false;
                        }
                        m.procedure
                    }
                    _ => Procedure {
                        ordered,
                        ..Procedure::new(choice.procedure.clone())
                    },
                });
                place(a, &choice, host);
                a.target_ref = target_reference(a, &choice, host);
                a.choice = Some(choice);
                // A save may hold one that gave up short of its place:
                // it sets out again. So does an escort that arrived in a
                // save from before escorts told their end: it tells it now.
                let again = |p: &Procedure| {
                    stands_to_go(p) && (p.kind == ProcedureKind::Escort || a.short_of_place())
                };
                if !told && a.procedure.as_ref().is_some_and(again) {
                    a.procedure = a.procedure.as_ref().map(|p| Procedure::new(p.kind.clone()));
                }
                // One resumed from a save where it was done told it then.
                // An activation says so itself ([`Procedure::tries`]): he
                // also stands where he found no way, and one moved off
                // his target does not activate it again.
                a.finished = match &a.procedure {
                    Some(p) if p.kind == ProcedureKind::Activate => p.tries > 0,
                    _ => told || a.done_now(),
                };
            }
        } else {
            branch_again(a, host, furniture);
        }
    }
    a.wish = wish_of(a);
}

/// Asks the running package's branches again (CK wiki "Follow
/// (Procedure)": a procedure may be "conditionalized out" while it runs):
/// another branch than the running one starts its procedure, with no
/// package event.
fn branch_again(a: &mut AiActor, host: &mut dyn AiHost, furniture: &mut FurnitureSet) {
    let actor = a.reference;
    let Some(p) = a.current.and_then(|i| a.packages.get(i)) else {
        return;
    };
    let Some(old) = a.choice.as_ref() else {
        return;
    };
    let id = p.id;
    let mut pass = |conds: &[Cond]| host.branch_conditions_pass(actor, id, conds);
    let Some(choice) = p.resolve_again(&mut pass, a.seed, old) else {
        return;
    };
    let moves = choice.location != old.location;
    if !turns(old, &choice) {
        a.choice = Some(choice);
        return;
    }
    a.mover = None;
    a.search = None;
    a.status = MoveStatus::Idle;
    if a.using.is_none() {
        furniture.release(actor);
    }
    a.procedure = Some(Procedure {
        ordered: a.procedure.as_ref().and_then(|p| p.ordered),
        ..Procedure::new(choice.procedure.clone())
    });
    // One at the same place keeps it: "near self" is where the package
    // started, not where the branch turned.
    if moves || a.centre.is_none() {
        place(a, &choice, host);
    }
    a.target_ref = target_reference(a, &choice, host);
    a.choice = Some(choice);
}

/// Whether `new` is another thing to do than `old`: what only allows
/// something else goes on as it is.
fn turns(old: &Choice, new: &Choice) -> bool {
    new.location != old.location || new.procedure != old.procedure || new.target != old.target
}

/// Takes the place a choice names: its point, the reference and the area.
fn place(a: &mut AiActor, choice: &Choice, host: &mut dyn AiHost) {
    let place = resolve_location(a, choice, host);
    a.centre = place.map(|p| p.0);
    a.at_place = place.is_some_and(|p| p.1);
    a.place_ref = place_reference(a, choice, host);
    a.area = match choice.location.map(|l| l.place) {
        Some(Location::InCell(_)) => IN_CELL_AREA,
        _ => choice.location.map_or(0.0, |l| l.radius).max(MIN_AREA),
    };
}

/// What the package gives the procedure besides its place and target.
#[derive(Clone, Copy)]
struct How {
    radius: f32,
    gait: sky_physics::Gait,
    allow: Allow,
    /// The goal ordered is made of the coordinates of another space
    /// ([`goes_elsewhere`]).
    elsewhere: bool,
}

/// One actor's turn of a tick.
struct Tick<'a, 'f> {
    f: &'a mut Frame<'f>,
    dt: f32,
    near: bool,
    cfg: &'a AiConfig,
    budget: &'a mut PathBudget,
    host: &'a mut dyn AiHost,
    events: &'a mut Vec<AiEvent>,
    stats: &'a mut TickStats,
    furniture: &'a mut FurnitureSet,
    crowd: &'a [(GlobalFormId, Vec2, f32)],
    /// A script restrains the actor, or the horse under it: it is ordered
    /// to stand, whatever its package or a fight would have it do.
    restrained: bool,
}

impl Tick<'_, '_> {
    fn evaluate(&mut self, a: &mut AiActor) {
        let time = &self.f.time;
        evaluate_package(
            a,
            time,
            self.dt,
            self.cfg,
            self.host,
            self.events,
            self.furniture,
        );
    }
}

fn tick_actor(a: &mut AiActor, t: &mut Tick<'_, '_>) {
    // 1. Package.
    t.evaluate(a);
    let (at, status) = (a.feet(), a.status);
    let (order, how) = decide(a, at, status, t);
    // It still stands, falls and is pushed as any other. But one goes onto
    // the marker its package has it hold, if the package has claimed it
    // (and it is not talking): the carriage horses are restrained as their
    // cell loads and are in harness in the game, Dawnguard's thralls as
    // their sleep begins, while ours still have the way there to walk
    // (TODO(unverified)).
    let harness = a.package().is_some_and(|p| {
        matches!(
            p.procedure,
            ProcedureKind::Sit | ProcedureKind::Sleep | ProcedureKind::UseIdleMarker
        )
    }) && t.furniture.seat_of(a.reference).is_some();
    let order = if t.restrained && (!harness || a.talking.is_some()) {
        Order::Stand
    } else {
        order
    };
    // Leaving a marker: back to its entry point.
    if let Some(seat) = a.using
        && order != Order::Use(seat)
    {
        a.using = None;
        // Let go, unless its procedure still holds it (a fight, after
        // which it sits again) or has taken another.
        if t.furniture.seat_of(a.reference) == Some(seat)
            && a.procedure.as_ref().and_then(Procedure::seat) != Some(seat)
        {
            t.furniture.release(a.reference);
        }
        // Out where it came in: the side it held the pose from.
        let side = a.pose.take().map(|p| p.1);
        if let Some(m) = t.furniture.marker(seat) {
            a.body = Body::Kinematic(
                side.filter(|s| m.allows(*s))
                    .map_or(m.entry, |s| m.entry_for(s)),
            );
        }
    }
    let listed = a.package().is_some_and(|p| p.default_list);
    walk(a, order, how, listed, t);

    // 4. A walk of the procedure's that ended (the body got there, or
    // there is no way) is taken now, not at the next tick: the steer of
    // section 2 judged the feet from before the move, and a far actor's
    // next tick is frames away (issue #300).
    if a.combat.is_some() || a.detour.is_some() || !matches!(order, Order::Go { .. }) {
        return;
    }
    arrive(a);
    let (at, status) = (a.feet(), a.status);
    if let Some(next) = walk_ended(a, at, status, how, t) {
        // The status was that walk's: the next one starts afresh.
        a.halt();
        // A marker reached is held at once, as its phase says.
        if let Order::Use(seat) = next {
            take_pose(a, t.furniture, seat);
        }
    }
}

/// A rider's turn: its own package and procedure, walked by its horse.
/// TODO(unverified): that the original hands the horse the whole package;
/// the rider only stands while it talks, and takes no furniture from the
/// saddle.
fn tick_mounted(rider: &mut AiActor, horse: &mut AiActor, t: &mut Tick<'_, '_>) {
    t.evaluate(rider);
    // A package that does not ask: it gets off at the next tick.
    if !rider.choice.as_ref().is_some_and(|c| c.allow.ride) {
        horse.halt();
    } else {
        let (at, status) = (horse.feet(), horse.status);
        let (order, how) = decide(rider, at, status, t);
        let order = match order {
            _ if t.restrained || rider.talking.is_some() => Order::Stand,
            Order::Use(_) => Order::Stand,
            order => order,
        };
        // A detour is the rider's, walked and ended by the horse.
        let own = std::mem::replace(&mut horse.detour, rider.detour);
        let listed = rider.package().is_some_and(|p| p.default_list);
        walk(horse, order, how, listed, t);
        rider.detour = std::mem::replace(&mut horse.detour, own);
        if rider.detour.is_none() && matches!(order, Order::Go { .. }) {
            arrive(horse);
            let (at, status) = (horse.feet(), horse.status);
            // Its own feet for what asks whether it is at its place.
            rider.body = Body::Kinematic(at);
            if walk_ended(rider, at, status, how, t).is_some() {
                horse.halt();
            }
        }
    }
    rider.body = Body::Kinematic(horse.feet());
    rider.yaw = horse.yaw;
    rider.blend = horse.blend.clone();
}

/// A walk whose body got to its goal in this tick's move.
fn arrive(a: &mut AiActor) {
    let feet = a.feet();
    if a.status == MoveStatus::Moving && a.mover.as_ref().is_some_and(|m| m.reached(feet)) {
        a.status = MoveStatus::Arrived;
    }
}

/// What the procedure of `a`, standing `at` with its walk at `status`,
/// orders now.
fn decide(a: &mut AiActor, at: Vec3, status: MoveStatus, t: &mut Tick<'_, '_>) -> (Order, How) {
    // Follow targets move: keep them current.
    let (radius, gait, mut allow) = match (a.choice.as_ref(), a.package()) {
        (Some(c), Some(p)) => (c.location.map_or(0.0, |l| l.radius), p.gait, c.allow),
        _ => (0.0, sky_physics::Gait::Walk, Allow::default()),
    };
    // A sandbox that lets sleep does so at its actor's night only.
    allow.sleeping = allow.sleeping && t.cfg.sleep.asleep(a.reference, &t.f.time);
    // One with an act looks at what it is aimed at.
    let act = a.act_pending().map(|(_, act)| act.target);
    let target = act.or_else(|| a.choice.as_ref().and_then(|c| c.target));
    a.target = target.and_then(|target| resolve_target(a, target, t.host));

    // 2. Procedure.
    let fights = a.combat.is_some();
    if !fights && a.detour.is_none() {
        look_again(a, at, status, t.host);
    }
    let order = match a.procedure.as_mut() {
        // An escort judges by where it stands whether it is there: a fight
        // that leads over its place, and on, is not its arrival.
        Some(p) if fights && p.kind == ProcedureKind::Escort => Order::Stand,
        Some(proc_) => proc_.update(&mut ProcInput {
            actor: a.reference,
            at,
            centre: a.centre,
            radius,
            area: a.area,
            target: a.target,
            place_ref: a.place_ref,
            target_ref: a.target_ref,
            gait,
            allow,
            // A detour's walk is not the procedure's, nor is a fight's.
            status: if a.detour.is_some() || a.combat.is_some() {
                MoveStatus::Idle
            } else {
                status
            },
            nav: t.f.nav,
            furniture: t.furniture,
            links: &mut HostLinks {
                host: t.host,
                actor: a.reference,
            },
            rng: &mut a.rng,
            dt: t.dt,
        }),
        None => Order::Stand,
    };
    let order = match (order, a.target.filter(|_| act.is_some())) {
        (Order::Stand, Some(to)) if a.activity() == Some(Activity::Standing) => {
            Order::Face(bearing(at, to).unwrap_or(a.yaw))
        }
        (order, _) => order,
    };
    let order = match (a.combat, a.detour) {
        (Some(c), _) => c,
        (None, Some(goal)) => Order::Go {
            goal,
            gait: sky_physics::Gait::Walk,
            tolerance: 48.0,
            face: None,
        },
        (None, None) => order,
    };
    let elsewhere = match order {
        // Asked only for a goal far enough to be searched for that way.
        Order::Go { goal, .. } if at.truncate().distance(goal.truncate()) >= STRAIGHT_REACH => {
            goes_elsewhere(a, goal, target, t.host)
        }
        _ => false,
    };
    (
        order,
        How {
            radius,
            gait,
            allow,
            elsewhere,
        },
    )
}

/// Whether `goal` is the position of the target or of the place of `a` when
/// that is in another space: there it means nothing here. A load door
/// toward such a space is no such position.
fn goes_elsewhere(a: &AiActor, goal: Vec3, target: Option<Target>, host: &mut dyn AiHost) -> bool {
    let actor = a.reference;
    if a.target == Some(goal) {
        let named = match target {
            Some(Target::Reference(r)) => Some(r),
            Some(Target::LinkedReference(kw)) => host.linked_reference(actor, kw),
            _ => None,
        };
        if named.is_some_and(|r| !host.shares_space(actor, r)) {
            return true;
        }
    }
    if a.centre != Some(goal) {
        return false;
    }
    match a.place_ref {
        Some(r) if host.position_of(r) == Some(goal) => !host.shares_space(actor, r),
        // The editor location standing in, with no door toward it.
        _ => goal == a.editor_feet && a.editor_cell.is_some_and(|c| !host.cell_here(actor, c)),
    }
}

/// The character controller of the actor `reference`. Standing still it
/// rests ([`Player::set_rests`]).
fn capsule_body(capsule: PlayerConfig, feet: Vec3, reference: GlobalFormId) -> Player {
    let mut p = Player::new(capsule, feet).with_capsule(reference.0);
    p.set_rests(true);
    p
}

/// Moves the body of `a` as `order` says.
fn walk(a: &mut AiActor, order: Order, how: How, listed: bool, t: &mut Tick<'_, '_>) {
    let start = Instant::now();
    walk_body(a, order, how, listed, t);
    t.stats.walking += start.elapsed();
}

fn walk_body(a: &mut AiActor, order: Order, how: How, listed: bool, t: &mut Tick<'_, '_>) {
    let allow = how.allow;
    let Tick {
        f,
        dt,
        near,
        cfg,
        budget,
        stats,
        furniture,
        crowd,
        host,
        ..
    } = t;
    let (dt, near) = (*dt, *near);
    let feet = a.feet();
    a.far_rest.left = (a.far_rest.left - dt).max(0.0);
    // Without collision under it a shut cage or gate would not hold it: a
    // walk only a default list asks for (`listed`: the list of the package
    // walked for, a rider's for its horse) waits until there is.
    let loose = !near || (f.collision.is_some() && !(f.ground_ready)(feet));
    let order = match order {
        Order::Go { .. } if loose && a.combat.is_none() && a.detour.is_none() && listed => {
            Order::Stand
        }
        // Near or far: the cart behind it stays where no ground is loaded.
        Order::Go { .. } if !(f.ground_ready)(feet) && host.draws_cart(a.reference) => Order::Stand,
        order => order,
    };
    let mut ahead = f32::INFINITY;
    let mut wish = Vec2::ZERO;
    let mut want_gait = sky_physics::Gait::Walk;
    // The heading its order keeps on the way.
    let mut keep = None;
    match order {
        Order::Stand => {
            a.mover = None;
            a.search = None;
            a.status = MoveStatus::Idle;
        }
        Order::Face(yaw) => {
            a.mover = None;
            a.search = None;
            a.status = MoveStatus::Idle;
            let gait = if a.combat.is_some() {
                sky_physics::Gait::Run
            } else {
                sky_physics::Gait::Walk
            };
            a.yaw = turn_toward(a.yaw, yaw, a.turn_rate(gait, false), dt);
        }
        Order::Use(seat) => {
            a.mover = None;
            a.search = None;
            a.status = MoveStatus::Idle;
            take_pose(a, furniture, seat);
            a.blend.update(0.0, dt);
            return;
        }
        Order::Go {
            goal,
            gait,
            tolerance,
            face,
        } => {
            keep = face.filter(|f| f.is_finite());
            // A change of gait goes on along the same path.
            let same = a
                .mover
                .as_mut()
                .is_some_and(|m| m.goal.distance(goal) < 64.0 && m.change(gait, tolerance));
            if !same {
                a.mover = Some(Mover::new(goal, gait, tolerance));
                a.search = None;
            }
            if let Some(m) = a.mover.as_mut() {
                let mut steer = m.steer(feet, dt);
                // A static path is the line to the marker: no search.
                let straight = walks_straight(allow, a.combat, a.detour, m);
                if steer == Steer::Repath && straight {
                    m.go_straight();
                    steer = m.steer(feet, 0.0);
                }
                if steer == Steer::Repath {
                    let t = Instant::now();
                    let ends = (feet, m.goal, m.stuck_twice());
                    let far = (how.elsewhere, &mut a.far_rest);
                    let r = run_search(&mut a.search, f.nav, ends, far, cfg, budget, stats);
                    stats.path_time += t.elapsed();
                    if let Some(r) = r {
                        stats.paths += 1;
                        a.stats.paths += 1;
                        match r {
                            Ok(p) => m.set_path(p),
                            Err(e) => {
                                stats.path_failures += 1;
                                a.stats.path_failures += 1;
                                // Off the navmesh but close: head straight
                                // for it (collision still applies).
                                let close =
                                    feet.truncate().distance(m.goal.truncate()) < STRAIGHT_REACH;
                                // Just after a load the navmesh is part
                                // read: the walk waits for the rest.
                                if f.nav.reading {
                                } else if matches!(e, PathError::NoStart | PathError::NoGoal)
                                    && close
                                {
                                    m.set_path(crate::navmesh::Path {
                                        points: vec![m.goal],
                                        triangles: 0,
                                        expanded: 0,
                                        landings: Vec::new(),
                                        short: false,
                                    });
                                } else {
                                    // The navmesh does not change in the
                                    // meantime: asking again is no use.
                                    m.give_up();
                                }
                            }
                        }
                        steer = m.steer(feet, 0.0);
                    } else {
                        stats.paths_waiting += 1;
                    }
                }
                match steer {
                    Steer::Go { direction, gait } => {
                        ahead = m.ahead(feet);
                        // Standing at its path's end, it is not pushed about.
                        wish = if crowd.is_empty() || direction == Vec2::ZERO {
                            direction
                        } else {
                            avoid(
                                a.reference,
                                feet.truncate(),
                                a.capsule.radius,
                                direction,
                                crowd,
                            )
                        };
                        want_gait = gait;
                        // A step aside is taken without turning round
                        // (but by one with no sideways speed, which turns
                        // about for it), and not off the navmesh: nothing
                        // falls for it.
                        if m.stepping_aside() {
                            keep = Some(a.yaw);
                            if !on_mesh_at(f.nav, feet, wish) {
                                wish = Vec2::ZERO;
                            }
                        }
                        a.status = MoveStatus::Moving;
                    }
                    Steer::Stop | Steer::Failed if a.combat.is_some() => {
                        // Within reach (or no way there): combat decides.
                        a.status = MoveStatus::Arrived;
                    }
                    Steer::Stop | Steer::Failed if a.detour.is_some() => {
                        // The detour is over; the procedure walks on.
                        end_detour(a, furniture);
                    }
                    Steer::Stop => a.status = MoveStatus::Arrived,
                    Steer::Failed => a.status = MoveStatus::Failed,
                    Steer::Repath => a.status = MoveStatus::Moving,
                }
            }
        }
    }

    // 3. Body.
    let speeds_of = |m: &Movement| match want_gait {
        sky_physics::Gait::Walk => m.walk,
        _ => m.run,
    };
    // A kept heading: its way at the side and back speeds, if it has them.
    let strafe = keep.and_then(|yaw| {
        let speeds = speeds_of(&a.movement());
        strafe_speed(speeds, heading(yaw), wish.normalize_or_zero())
    });
    // The speed past which its turn would not bring it to what it heads
    // for.
    let mut bend = f32::INFINITY;
    // What it is slowed by is no time to make way in either: one brought
    // to a stand (two frost spells) goes on when that ends.
    let slowed = dt * (1.0 - a.speed_mult).max(0.0);
    if strafe.is_some() {
        if let Some(m) = &mut a.mover {
            m.turning(slowed);
        }
        let rate = a.turn_rate(want_gait, true);
        a.yaw = turn_toward(a.yaw, keep.unwrap_or(a.yaw), rate, dt);
    } else if wish != Vec2::ZERO {
        let want = wish.y.atan2(wish.x);
        // With its way behind it, it turns about where it stands.
        let along = heading(a.yaw).dot(wish.normalize_or_zero());
        let rate = a.turn_rate(want_gait, along > 0.0);
        a.yaw = turn_toward(a.yaw, want, rate, dt);
        if let Some(m) = &mut a.mover
            && along < 0.5
        {
            m.turning(dt);
        } else if let Some(m) = &mut a.mover {
            m.turning(slowed);
        }
        // At speed `v` it goes round a circle of radius `v / rate`, and
        // the circle along its facing that meets a point `ahead` off has
        // radius `ahead / 2 sin`. Any faster and a slow turner circles
        // what is close beside it.
        // TODO(unverified): how the original takes a bend it cannot make.
        let sin = heading(a.yaw).perp_dot(wish.normalize_or_zero()).abs();
        if sin >= 1e-3 {
            bend = rate * ahead / (2.0 * sin);
        }
    }
    let facing = heading(a.yaw);
    let along = match strafe {
        Some(_) => wish,
        // Move along the facing, slowing while turning.
        None => facing * wish.dot(facing).max(0.0),
    };
    let use_physics = near && f.collision.is_some() && (f.ground_ready)(feet);
    let before = a.feet();
    let shove = std::mem::take(&mut a.shove);
    // The gait's speed, or the animation's pace when it moves the actor.
    let gait_of = |m: &Movement| speeds_of(m).forward;
    let gait_speed = strafe.map_or_else(
        || (gait_of(&a.movement()) * a.speed_mult).min(bend),
        |s| s * a.speed_mult,
    );
    // The capsule's own gait: what its speed scale is relative to.
    let base_speed = gait_of(&a.capsule.movement);
    if let Some((_, age)) = &mut a.pace {
        *age += dt;
    }
    // The animation corrects the gait's speed by a little, to keep the
    // feet on the ground; it does not set it, for the speeds of
    // combat and following rely on the movement type's.
    let pace = a
        .pace
        .filter(|(_, age)| *age <= PACE_TTL)
        // A movement type's speed may be negative or no number.
        .map(|(p, _)| {
            let gait = gait_speed.max(0.0);
            p.clamp(gait * PACE_SLACK.0, gait * PACE_SLACK.1)
        });
    // Not past what it heads for: an actor stepped a second at a time
    // would run past its goal, back and past it again.
    let mut speed = pace.unwrap_or(gait_speed);
    if dt > 0.0 {
        speed = speed.min(ahead / dt);
    }
    match (&mut a.body, use_physics) {
        (Body::Physics(p), true) => {
            if let Some(w) = f.collision.as_deref_mut() {
                p.shove(w, shove, dt);
                let input = MoveInput {
                    wish: along,
                    // The capsule's forward speed, scaled, is the speed
                    // worked out above whatever way it walks.
                    facing: strafe.and_then(|_| along.try_normalize()).unwrap_or(facing),
                    gait: want_gait,
                    jump: false,
                    ..MoveInput::default()
                };
                p.set_speed_scale(speed / base_speed.max(1.0));
                let steps = ((dt / STEP).ceil() as usize).clamp(1, 4);
                let sdt = dt / steps as f32;
                // Stuck on this walk: squeeze past other actors.
                p.set_squeeze(a.mover.as_ref().is_some_and(Mover::was_stuck));
                for _ in 0..steps {
                    p.step(w, &input, sdt);
                }
                stair_assist(p, w, f.nav, before, along * speed * dt, &a.capsule);
            }
        }
        (body @ Body::Kinematic(_), true) => {
            *body = Body::Physics(Box::new(capsule_body(a.capsule, before, a.reference)));
        }
        (body @ Body::Physics(_), false) => {
            *body = Body::Kinematic(before);
        }
        (Body::Kinematic(at), false) => {
            let step = along * speed * dt + shove.truncate();
            let next = *at + step.extend(0.0);
            // A static path leaves the navmesh: its height is that of
            // the line to the marker.
            let line = a
                .mover
                .as_ref()
                .filter(|m| walks_straight(allow, a.combat, a.detour, m));
            // A navmesh-only walker jumps down a ledge at once: between
            // its top and its foot there is no mesh to walk on.
            let landing = a.mover.as_ref().and_then(Mover::landing);
            // Else: stay on the navmesh: snap to its plane, refuse to leave
            // it or to drop to a floor far from the feet (an actor placed
            // where no navmesh is stays put).
            match f.nav.locate(next + Vec3::Z * 32.0) {
                _ if let Some(foot) = landing.filter(|_| speed > 0.0) => *at = foot,
                _ if line.is_some() => {
                    let goal = line.map_or(*at, |m| m.goal);
                    let left = goal.truncate().distance(at.truncate());
                    let share = (step.length() / left.max(1.0)).clamp(0.0, 1.0);
                    *at = next.with_z(at.z + (goal.z - at.z) * share);
                }
                Some((t, p)) if p.truncate().distance(next.truncate()) < 1.0 => {
                    let z = f.nav.height_on(t, next.truncate()).unwrap_or(p.z);
                    if (z - at.z).abs() <= STAND_TOLERANCE {
                        *at = Vec3::new(next.x, next.y, z);
                    }
                }
                // Just off an edge (path corners lie on the boundary):
                // slide along it.
                Some((_, p))
                    if p.truncate().distance(next.truncate()) <= SLIDE
                        && (p.z - at.z).abs() <= STAND_TOLERANCE =>
                {
                    *at = p;
                }
                _ if f.nav.is_empty() => *at = next,
                _ => {}
            }
        }
    }
    // Never out of the world.
    let mut rescued = false;
    let after = a.feet();
    if let Some((t, p)) = f.nav.locate(after + Vec3::Z * 32.0)
        && p.truncate().distance(after.truncate()) < 1.0
        && let Some(z) = f.nav.height_on(t, after.truncate())
    {
        let below = after.z - z;
        a.stats.lowest_below_nav = a.stats.lowest_below_nav.min(below);
        if below < -RESCUE_DEPTH {
            a.stats.rescues += 1;
            let fixed = Vec3::new(after.x, after.y, z);
            a.body = match &a.body {
                Body::Physics(_) => {
                    let mut p = capsule_body(a.capsule, fixed, a.reference);
                    p.teleport(fixed);
                    Body::Physics(Box::new(p))
                }
                Body::Kinematic(_) => Body::Kinematic(fixed),
            };
            rescued = true;
        }
    }
    // A capsule moved on the navmesh goes along, as does a rescued one
    // (one moved through the collision world carries its own).
    if (rescued || matches!(a.body, Body::Kinematic(_)))
        && let Some(w) = f.collision.as_deref_mut()
    {
        w.move_actor(a.reference.0, a.feet());
    }
    let moved = (a.feet() - before).truncate().length();
    a.stats.walked += moved;
    let measured = if dt > 0.0 { moved / dt } else { 0.0 };
    // The share of the asked move the world allowed: a wall slows the
    // walk clips, the animation's pace does not.
    let asked = along.length() * speed * dt;
    let share = if asked > 1e-3 {
        (moved / asked).clamp(0.0, 1.0)
    } else {
        1.0
    };
    a.blend
        .update_driven(measured, along.length() * gait_speed * share, dt);
}

/// How fast, at `speeds`, a body facing `facing` goes the way of the unit
/// vector `wish`. It is that way it goes, whatever the two speeds: its path
/// may lead round something its foe is seen over. None: it has no sideways
/// speed (the wolf's, the mammoth's movement types) and would not go mostly
/// backwards, so it turns to its way.
fn strafe_speed(speeds: Speeds, facing: Vec2, wish: Vec2) -> Option<f32> {
    let right = Vec2::new(facing.y, -facing.x);
    let (ahead, across) = (wish.dot(facing), wish.dot(right));
    // A movement type's speed may be negative, no number or endless.
    let sane = |v: f32| {
        if v.is_finite() {
            v.clamp(0.0, MAX_PACE)
        } else {
            0.0
        }
    };
    let side = sane(if across >= 0.0 {
        speeds.right
    } else {
        speeds.left
    });
    if side == 0.0 && across.abs() > -ahead {
        return None;
    }
    let along = sane(if ahead >= 0.0 {
        speeds.forward
    } else {
        speeds.back
    });
    Some(Vec2::new(ahead * along, across * side).length())
}

/// The order that follows a walk that ended, from the procedure of `a`.
fn walk_ended(
    a: &mut AiActor,
    at: Vec3,
    status: MoveStatus,
    how: How,
    t: &mut Tick<'_, '_>,
) -> Option<Order> {
    let How {
        radius,
        gait,
        allow,
        ..
    } = how;
    // A travel whose place has moved on has not got there: it sets out
    // again at the next tick.
    if look_again(a, at, status, t.host) {
        a.halt();
        return None;
    }
    a.procedure.as_mut()?.end_walk(&mut ProcInput {
        actor: a.reference,
        at,
        centre: a.centre,
        radius,
        area: a.area,
        target: a.target,
        place_ref: a.place_ref,
        target_ref: a.target_ref,
        gait,
        allow,
        status,
        nav: t.f.nav,
        furniture: t.furniture,
        links: &mut HostLinks {
            host: t.host,
            actor: a.reference,
        },
        rng: &mut a.rng,
        dt: 0.0,
    })
}

/// A travel to a place near a reference that has since gone elsewhere, as
/// one who walks about does, sets out for where it is now, once it stands
/// or its walk has ended (the CK wiki's "Travel (Procedure)": done when the
/// actor gets to the location). Whether it did.
///
/// TODO(unverified): when the original looks for the reference again; it
/// may turn after it on the way.
fn look_again(a: &mut AiActor, at: Vec3, status: MoveStatus, host: &mut dyn AiHost) -> bool {
    let actor = a.reference;
    let Some(p) = &a.procedure else {
        return false;
    };
    let over = p.phase == Phase::Standing || status == MoveStatus::Arrived;
    // A walk to furniture it was told to use is left alone: starting
    // over there would drop the order and keep the claim.
    if p.kind != ProcedureKind::Travel || !over || p.seat().is_some() {
        return false;
    }
    let Some(location) = a.choice.as_ref().and_then(|c| c.location) else {
        return false;
    };
    let reference = match location.place {
        Location::NearReference(r) => Some(r),
        Location::NearLinkedReference(kw) => host.linked_reference(actor, kw),
        _ => None,
    };
    let Some(reference) = reference else {
        return false;
    };
    let (Some(was), Some(now)) = (a.centre, host.way_to(actor, reference)) else {
        return false;
    };
    let near = arrival_tolerance(location.radius);
    if within(was, now, near) || within(at, now, near) {
        return false;
    }
    a.centre = Some(now);
    a.at_place = is_here(host, actor, reference);
    a.procedure = Some(Procedure {
        ordered: p.ordered,
        ..Procedure::new(ProcedureKind::Travel)
    });
    true
}

/// Whether this walk is a static path's: its package's own walk (no
/// fight, no detour) to a place that is a place.
/// TODO(unverified): that "Static Pathing?" means the straight line from
/// marker to marker; the CK wiki lists the input without a description,
/// and the opening's road markers stand in holes of the navmesh.
fn walks_straight(allow: Allow, fight: Option<Order>, detour: Option<Vec3>, m: &Mover) -> bool {
    allow.static_path && fight.is_none() && detour.is_none() && m.goal.is_finite()
}

/// How far ahead of its step aside a walker looks for navmesh.
const SIDESTEP_LOOK: f32 = 48.0;

/// Whether the navmesh goes on a short way from `feet` along `way`, at
/// about their height.
fn on_mesh_at(nav: &NavWorld, feet: Vec3, way: Vec2) -> bool {
    let ahead = feet + (way * SIDESTEP_LOOK).extend(0.0);
    nav.locate(ahead).is_some_and(|(_, p)| {
        p.truncate().distance(ahead.truncate()) < 1.0 && (p.z - feet.z).abs() <= STAND_TOLERANCE
    })
}

/// Puts `a` on the marker of `seat`, in its pose: facing its way (the
/// body is out of the collision world while it holds it).
fn take_pose(a: &mut AiActor, furniture: &FurnitureSet, seat: Seat) {
    let Some(m) = furniture.marker(seat) else {
        return;
    };
    a.body = Body::Kinematic(m.at);
    a.yaw = m.yaw;
    a.using = Some(seat);
    let bedroll = furniture.get(seat.furniture).is_some_and(|f| f.bedroll);
    let side = furniture.side(seat).unwrap_or(m.side);
    a.pose = Some((m.kind, side, bedroll));
}

/// Seconds a pace told by [`Ai::set_pace`] holds without being told again.
pub const PACE_TTL: f32 = 0.5;
/// How far the animation's pace may move an actor from its gait's speed,
/// as factors of it: the pace corrects the gait, so the creatures' speeds
/// stay near their movement types'.
pub const PACE_SLACK: (f32, f32) = (0.75, 1.25);
/// Fastest an animation moves an actor (units per second).
pub const MAX_PACE: f32 = 2000.0;

/// A capsule that made less than this share of the move it was asked for
/// counts as blocked (the stair step).
pub const STAIR_BLOCKED: f32 = 0.25;
/// The step ahead must rise at least this much for the stair step.
pub const STAIR_MIN_RISE: f32 = 4.0;

/// Issue #140: the capsule controller stops at some steps of steep
/// stairs at walking speed (the Bannered Mare's: 21-unit risers on
/// 16-unit treads; its autostep finds no room to rise against the riser
/// it presses on), though it runs up them. A capsule that was asked to
/// move by `want` from `before` and made less than [`STAIR_BLOCKED`] of
/// it, with the navmesh just ahead risen by [`STAIR_MIN_RISE`] to the
/// step height, is lifted onto the step, if its head has the room.
/// Unverified: the original's controller climbs them on its own; this
/// only stands in for it.
fn stair_assist(
    p: &mut Player,
    w: &CollisionWorld,
    nav: &NavWorld,
    before: Vec3,
    want: Vec2,
    capsule: &PlayerConfig,
) {
    let wanted = want.length();
    let at = p.feet();
    if wanted <= 0.0 || (at - before).truncate().length() >= wanted * STAIR_BLOCKED {
        return;
    }
    let Some(dir) = want.try_normalize() else {
        return;
    };
    // The step ahead, as the collision has it; the navmesh must go there
    // (stairs, not a table or a sill).
    let ahead = at.truncate() + dir * (capsule.radius + STAIR_MIN_RISE);
    let Some(ground) = w.ground_below(
        ahead.extend(at.z + capsule.step_height + 1.0),
        capsule.step_height + 1.0,
    ) else {
        return;
    };
    let rise = ground - at.z;
    if !(STAIR_MIN_RISE..=capsule.step_height).contains(&rise) {
        return;
    }
    let on_nav = nav
        .locate(ahead.extend(ground + STAIR_MIN_RISE))
        .is_some_and(|(t, q)| {
            q.truncate().distance(ahead) < 1.0
                && nav
                    .height_on(t, ahead)
                    .is_some_and(|z| (z - ground).abs() <= capsule.step_height)
        });
    if !on_nav {
        return;
    }
    let head = at + Vec3::Z * capsule.height;
    if w.world_ray(head, Vec3::Z, rise + 1.0).is_some() {
        return;
    }
    p.teleport(at + Vec3::Z * (rise + 1.0));
}

/// The reference a package's choice names as its place (else its
/// target): the bed, chair or patrol start it is about.
fn place_reference(a: &AiActor, c: &Choice, host: &mut dyn AiHost) -> Option<GlobalFormId> {
    let place = c.location.and_then(|l| match l.place {
        Location::NearReference(r) => Some(r),
        Location::NearLinkedReference(kw) => host.linked_reference(a.reference, kw),
        _ => None,
    });
    place.or_else(|| match c.target? {
        Target::Reference(r) => Some(r),
        Target::LinkedReference(kw) => host.linked_reference(a.reference, kw),
        _ => None,
    })
}

/// The reference a package's choice names as its target.
fn target_reference(a: &AiActor, c: &Choice, host: &mut dyn AiHost) -> Option<GlobalFormId> {
    match c.target? {
        Target::Reference(r) => Some(r),
        Target::LinkedReference(kw) => host.linked_reference(a.reference, kw),
        _ => None,
    }
}

/// Where a package's location sends the actor, and whether that is the
/// place itself rather than the way out toward it or what stands in for a
/// place not found.
fn resolve_location(a: &AiActor, p: &Choice, host: &mut dyn AiHost) -> Option<(Vec3, bool)> {
    let l = p.location?;
    let actor = a.reference;
    let reference = |host: &mut dyn AiHost, r| {
        let way = host.way_to(actor, r)?;
        Some((way, is_here(host, actor, r)))
    };
    Some(match l.place {
        Location::NearReference(r) => reference(host, r)?,
        Location::InCell(c) => match host.way_into(actor, c) {
            Some(way) => (way, false),
            None => {
                let at_home = a.editor_cell == Some(c);
                let at = if at_home { a.editor_feet } else { a.feet() };
                (
                    at,
                    (at_home || a.cell == Some(c)) && host.cell_here(actor, c),
                )
            }
        },
        // An alias left here is not filled, and other kinds of place are
        // not done: the editor location stands in for them.
        Location::NearEditorLocation | Location::Alias(_) | Location::Other(_) => {
            let own = l.place == Location::NearEditorLocation
                && a.editor_cell.is_none_or(|c| host.cell_here(actor, c));
            match a.editor_cell.and_then(|c| host.way_into(actor, c)) {
                Some(way) => (way, false),
                None => (a.editor_feet, own),
            }
        }
        Location::NearSelf => (a.feet(), true),
        Location::NearLinkedReference(kw) => {
            let r = host.linked_reference(actor, kw)?;
            reference(host, r)?
        }
    })
}

fn resolve_target(a: &AiActor, t: Target, host: &mut dyn AiHost) -> Option<Vec3> {
    match t {
        Target::Reference(r) => host.position_of(r),
        Target::LinkedReference(kw) => {
            let r = host.linked_reference(a.reference, kw)?;
            host.position_of(r)
        }
        Target::SelfRef => Some(a.feet()),
        Target::Alias(_) | Target::Other(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::navmesh::{Edge, NavMeshData, NavTri};

    #[test]
    fn a_step_aside_stays_on_the_navmesh() {
        let mut nav = NavWorld::new();
        nav.add(Arc::new(NavMeshData {
            room: None,
            id: GlobalFormId(1),
            vertices: vec![Vec3::ZERO, Vec3::X * 300.0, Vec3::Y * 300.0],
            triangles: vec![NavTri {
                vertices: [0, 1, 2],
                edges: [Edge::None; 3],
                flags: 0,
            }],
            doors: Vec::new(),
        }));
        let at = Vec3::new(20.0, 100.0, 0.0);
        assert!(on_mesh_at(&nav, at, Vec2::X));
        assert!(!on_mesh_at(&nav, at, -Vec2::X), "off the edge");
        assert!(!on_mesh_at(&nav, at + Vec3::Z * 200.0, Vec2::X), "below");
        assert!(!on_mesh_at(&nav, at, Vec2::NAN));
    }

    #[test]
    fn a_far_walk_elsewhere_does_not_wait_out_the_rest_of_another() {
        // A strip of eight triangles going east.
        let corner = |i: u32| Vec3::new((i / 2) as f32, (i % 2) as f32, 0.0) * 200.0;
        let mut nav = NavWorld::new();
        nav.add(Arc::new(NavMeshData {
            room: None,
            id: GlobalFormId(1),
            vertices: (0..10).map(corner).collect(),
            triangles: (0..8)
                .map(|i| {
                    // Each shares its edge 1 or 2 with the next.
                    let vs = if i % 2 == 0 {
                        [i, i + 2, i + 1]
                    } else {
                        [i, i + 1, i + 2]
                    };
                    let link = |t: i32| match u32::try_from(t) {
                        Ok(t) if t < 8 => Edge::Local(t),
                        _ => Edge::None,
                    };
                    let (back, on) = (link(i as i32 - 1), link(i as i32 + 1));
                    let edges = if i % 2 == 0 {
                        [back, on, Edge::None]
                    } else {
                        [Edge::None, on, back]
                    };
                    NavTri {
                        vertices: vs,
                        edges,
                        flags: 0,
                    }
                })
                .collect(),
            doors: Vec::new(),
        }));
        let (cfg, mut rest) = (AiConfig::default(), FarRest::default());
        let mut run = |goal: Vec3| {
            let (mut search, mut stats) = (None, TickStats::default());
            let mut budget = PathBudget {
                nodes: 100,
                searches: 1,
            };
            let ends = (Vec3::new(50.0, 100.0, 0.0), goal, false);
            let far = (false, &mut rest);
            let r = run_search(&mut search, &nav, ends, far, &cfg, &mut budget, &mut stats);
            (r.expect("ended"), stats.path_nodes)
        };
        // West of the mesh: the walk there gains nothing, and rests.
        let west = Vec3::new(-9000.0, 100.0, 0.0);
        let (first, expanded) = run(west);
        assert!(first.is_err() && expanded > 0);
        let (again, expanded) = run(west + Vec3::Y * 100.0);
        assert!(again.is_err());
        assert_eq!(expanded, 0, "the same walk rests");
        // East of it the mesh leads some of the way.
        let east = Vec3::new(9000.0, 100.0, 0.0);
        assert!(run(east).0.is_ok(), "another walk is searched");
    }
}
