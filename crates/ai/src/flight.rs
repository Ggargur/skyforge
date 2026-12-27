//! Flying creatures: a body that steers in three dimensions, and the
//! phases a dragon goes through (on the ground, taking off, flying,
//! hovering, landing).
//!
//! A [`Flier`] is a point with a heading and a pitch. Each step it turns
//! toward where its [`Order`] wants it, at the turn rate of the movement
//! type it flies with (`Dragon_Flying_MT`, `Dragon_Hovering_MT`), changes
//! its pitch to climb or dive toward the goal's height, and changes its
//! speed within the acceleration and deceleration of the dragon's
//! behavior graph (the defaults of its `MaxAcc` and `MaxDec` variables,
//! 1541 and 3460, as constants: the graph's own are not read).
//! It moves along its heading, so the path it flies is a curve: a circle
//! cannot be tighter than `speed / turn rate` (see
//! [`Flier::turn_radius`]).
//!
//! # Perches
//!
//! Told to land on a perch ([`Flier::set_perch`]) a flier ends on the
//! place itself, at its height and by the order's heading: it goes out to
//! a point far behind the perch, flies the line slowly, and starts the
//! glide only once it is on it; near the perch and off the line, it goes
//! out again. The glide ends on the point with no slide.
//!
//! # Phases and the graph
//!
//! The vanilla dragon graph (`dragonbehavior.hkx`) has a state per phase
//! (`ST_Ground`, `ST_TakeOff`, `ST_Flight`, `ST_Hover`, `ST_Land`) and
//! takes events to move between them. The flier says which event to send
//! ([`Cue`]) when it changes phase, and is told which state the graph is
//! in ([`GraphPose`]) so that the take-off and landing clips, which move
//! the dragon in the original, last as long as the graph plays them:
//!
//! | Phase | Entered by | Left when |
//! |---|---|---|
//! | [`Phase::Grounded`] | landing is over | an order asks to fly: sends `TakeOff` |
//! | [`Phase::TakingOff`] | `TakeOff` | the graph is in `ST_Flight` |
//! | [`Phase::Flying`] | the take-off clip ends | a hover order sends `HoverStart`; a landing order near its approach sends `FlyStopDefault` |
//! | [`Phase::Hovering`] | `HoverStart` | any other order sends `HoverToCruise` |
//! | [`Phase::Landing`] | `FlyStopDefault` | the graph is back in `ST_Ground` |
//!
//! `BeginLand` is sent once the dragon is [`BEGIN_LAND_HEIGHT`] above the
//! ground; the graph's approach clip then gives way to its touch-down.
//! Without a graph (`pose` is `None`) the take-off and landing last
//! [`TAKE_OFF_TIME`] and [`TOUCH_DOWN_TIME`].
//!
//! # Sources
//!
//! The speeds and turn rates are the `SPED` floats of the movement types
//! the dragon race names (`FLMV`; UESP's and xEdit's `MOVT` layouts), the
//! acceleration the graph's own variables, the events and states those of
//! the shipped behavior graph. The climb rates, glide angle, approach
//! distances and every other number below are TODO(unverified): no public
//! source gives the original's.

use glam::{Vec2, Vec3};

/// What a flying race moves at, from its flying and hovering movement
/// types.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlightSpeeds {
    /// Forward speed of the flying type's walk (`Dragon_Flying_MT`: 2000
    /// units a second): the cruise.
    pub cruise: f32,
    /// Forward speed of its run (7400): the fastest.
    pub fast: f32,
    /// Radians a second the flier turns at while flying.
    pub turn: f32,
    /// Radians a second it turns at while hovering
    /// (`Dragon_Hovering_MT`).
    pub hover_turn: f32,
}

impl Default for FlightSpeeds {
    /// The dragon's: `Dragon_Flying_MT` and `Dragon_Hovering_MT` of
    /// `Skyrim.esm`.
    fn default() -> Self {
        FlightSpeeds {
            cruise: 2000.0,
            fast: 7400.0,
            turn: std::f32::consts::FRAC_PI_2,
            hover_turn: std::f32::consts::FRAC_PI_4,
        }
    }
}

/// The fastest a flier is taken to go, units a second (a record can say
/// anything).
pub const MAX_SPEED: f32 = 50_000.0;
/// The fastest it is taken to turn, radians a second.
pub const MAX_TURN: f32 = 12.0;

impl FlightSpeeds {
    /// The speeds with whatever is not a positive number (a record's
    /// `NaN`, zero, negative) taken from the dragon's, and the rest cut to
    /// [`MAX_SPEED`] and [`MAX_TURN`].
    pub fn sanitized(self) -> FlightSpeeds {
        let d = FlightSpeeds::default();
        let pick = |v: f32, or: f32, max: f32| {
            if v.is_finite() && v > 0.0 {
                v.min(max)
            } else {
                or
            }
        };
        let cruise = pick(self.cruise, d.cruise, MAX_SPEED);
        FlightSpeeds {
            cruise,
            fast: pick(self.fast, d.fast, MAX_SPEED).max(cruise),
            turn: pick(self.turn, d.turn, MAX_TURN),
            hover_turn: pick(self.hover_turn, d.hover_turn, MAX_TURN),
        }
    }
}

/// Units a second squared the speed rises at (`MaxAcc` in the dragon
/// graph).
pub const ACCELERATION: f32 = 1541.0;
/// Units a second squared the speed falls at (`MaxDec`).
pub const DECELERATION: f32 = 3460.0;
/// Steepest climb or dive, radians. TODO(unverified).
pub const MAX_PITCH: f32 = 0.6;
/// Radians a second the pitch changes at. TODO(unverified).
pub const PITCH_RATE: f32 = 0.7;
/// Units a second the dragon climbs while its take-off clip plays.
/// TODO(unverified).
pub const TAKE_OFF_CLIMB: f32 = 450.0;
/// Units a second it moves forward while taking off. TODO(unverified).
pub const TAKE_OFF_SPEED: f32 = 500.0;
/// Seconds a take-off lasts when no graph says (`pose` of [`Flier::step`]
/// is `None`), and the longest one lasts with a graph. TODO(unverified).
pub const TAKE_OFF_TIME: f32 = 3.0;
/// The longest a take-off lasts: a graph that never reaches its flight
/// state does not keep the dragon climbing for ever.
pub const TAKE_OFF_TIMEOUT: f32 = 10.0;
/// Seconds the touch-down lasts without a graph. TODO(unverified).
pub const TOUCH_DOWN_TIME: f32 = 2.0;
/// The longest the touch-down lasts with a graph.
pub const TOUCH_DOWN_TIMEOUT: f32 = 10.0;
/// Height above the ground at which `BeginLand` is sent. TODO(unverified).
pub const BEGIN_LAND_HEIGHT: f32 = 400.0;
/// Lowest a dragon flies above the ground, landing aside.
/// TODO(unverified).
pub const MIN_CLEARANCE: f32 = 300.0;
/// Height above the ground at which the feet touch it. TODO(unverified).
pub const TOUCH_DOWN_HEIGHT: f32 = 8.0;
/// Glide angle of the landing approach, radians. TODO(unverified).
pub const GLIDE: f32 = 0.2;
/// Speed of the landing approach, units a second. TODO(unverified).
pub const LAND_SPEED: f32 = 900.0;
/// Fastest it moves while hovering. TODO(unverified).
pub const HOVER_SPEED: f32 = 250.0;
/// A hover goal this close counts as reached.
pub const HOVER_REACH: f32 = 96.0;
/// A landing begins this many turn radii from the landing place.
/// TODO(unverified).
pub const APPROACH_RADII: f32 = 4.0;
/// The line to a perch ([`Flier::set_perch`]) is joined from at least this
/// many turn radii behind it...
const PERCH_JOIN: f32 = 4.0;
/// ...by flying to the point this many behind it.
const PERCH_ENTRY: f32 = 6.0;
/// The glide onto a perch starts no nearer than this many turn radii. A
/// flier that is not on the line by then has missed it.
const PERCH_SHORT: f32 = 1.5;
/// How far beside the line, in turn radii, and how far in radians from its
/// heading the glide onto a perch may start.
const PERCH_ACROSS: f32 = 0.2;
const PERCH_YAW: f32 = 0.3;
/// How far above or below the glide slope it may start, units.
const PERCH_HEIGHT: f32 = 500.0;

/// What the flier is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Phase {
    #[default]
    Grounded,
    TakingOff,
    Flying,
    Hovering,
    Landing,
}

/// Where the dragon's behavior graph is, as far as the flier cares
/// (the state of the graph's top state machine).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraphPose {
    Ground,
    TakeOff,
    Flight,
    Hover,
    Land,
}

/// What the flier is asked to do.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Order {
    /// Stay on the ground; in the air, hover where it is.
    Stay,
    /// Fly a circle around `centre` (its height is the flight height),
    /// counter-clockwise unless `clockwise`.
    Circle {
        centre: Vec3,
        radius: f32,
        clockwise: bool,
    },
    /// Fly to `goal`, then circle there at `radius`.
    FlyTo { goal: Vec3 },
    /// Hover at `at`.
    Hover { at: Vec3 },
    /// Land at `at` (a point on the ground) facing `heading` (radians
    /// counter-clockwise from +x).
    Land { at: Vec3, heading: f32 },
}

impl Order {
    /// Whether every number of the order is finite.
    pub fn is_finite(&self) -> bool {
        match *self {
            Order::Stay => true,
            Order::Circle { centre, radius, .. } => centre.is_finite() && radius.is_finite(),
            Order::FlyTo { goal } => goal.is_finite(),
            Order::Hover { at } => at.is_finite(),
            Order::Land { at, heading } => at.is_finite() && heading.is_finite(),
        }
    }
}

/// What the package of a flying race asks of it
/// ([`crate::AiActor::flight_wish`]): the procedures a dragon's packages
/// have (`Orbit`, `Hover`, and `Sit` at a perch).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Wish {
    /// Circle `centre` (the package's place, on the ground; the flier
    /// flies above it) within `radius` of it.
    Orbit { centre: Vec3, radius: f32 },
    /// Hang over `at`, `height` above it when the package says how far.
    Hover { at: Vec3, height: Option<u16> },
    /// Come down at `at` (a perch, or what the package sits on: `on`).
    Perch {
        at: Vec3,
        on: Option<sky_loadorder::GlobalFormId>,
    },
    /// A `Patrol`: along the chain of linked references from `start`,
    /// by air where the chain is in the air. `over`: it was flown to its
    /// end.
    Patrol {
        start: sky_loadorder::GlobalFormId,
        over: bool,
    },
}

/// Who ordered a flight: what may end or change it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Source {
    /// The viewer's `--fly-actor` or a script: the flight goes on until
    /// whoever ordered it ends it.
    #[default]
    Manual,
    /// The actor's package (`Orbit`, `Hover`, a perch).
    Package,
    /// The actor's fight ([`crate::dragon`]).
    Combat,
}

/// The most flights a save keeps (the game flies a few at a time).
pub const MAX_FLIGHTS: usize = 256;

/// A flight in a save: the actor, how its flier moves and what it was
/// ordered. The place is the actor's own (the reference's placement).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlightMemory {
    pub reference: sky_loadorder::GlobalFormId,
    pub state: FlierState,
    pub order: Order,
    pub source: Source,
}

/// What to tell the graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cue {
    /// `TakeOff`: the graph's `ST_Ground` goes into `ST_TakeOff`.
    TakeOff,
    /// `HoverStart`: `ST_Flight` into `ST_Hover`.
    HoverStart,
    /// `HoverToCruise`: `ST_Hover` back into `ST_Flight`.
    HoverToCruise,
    /// `FlyStopDefault`: `ST_Flight` into `ST_Land`.
    Land,
    /// `BeginLand`: the landing machine goes from its approach clip to
    /// its touch-down.
    BeginLand,
}

impl Cue {
    /// The graph event that carries it.
    pub fn event(self) -> &'static str {
        match self {
            Cue::TakeOff => "TakeOff",
            Cue::HoverStart => "HoverStart",
            Cue::HoverToCruise => "HoverToCruise",
            Cue::Land => "FlyStopDefault",
            Cue::BeginLand => "BeginLand",
        }
    }
}

/// A body that flies. See the module docs.
#[derive(Debug, Clone, PartialEq)]
pub struct Flier {
    pos: Vec3,
    yaw: f32,
    pitch: f32,
    /// Speed along the heading.
    speed: f32,
    phase: Phase,
    /// Seconds in the phase.
    time: f32,
    /// Radians a second the heading changed at over the last step
    /// (positive turns left).
    turning: f32,
    /// `BeginLand` was sent in this landing.
    begun: bool,
    /// The last landing's place and heading: the dragon turns to it as it
    /// touches down. Onto a perch (`true`) it ends on the place itself.
    touch_down: Option<(Vec3, f32, bool)>,
    /// Its landing order is to a perch ([`Flier::set_perch`]).
    perch: bool,
    /// It has gone far enough behind a perch and flies its line.
    inbound: bool,
    /// What it turns to while it hangs over its place ([`Flier::look_at`]).
    look: Option<Vec3>,
    /// Its clearance held it up this step.
    raised: bool,
    speeds: FlightSpeeds,
}

/// What a [`Flier`] keeps besides where it is and what it can do: its
/// heading and motion and the phase it is in, for a save
/// ([`Flier::state`], [`Flier::resume`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlierState {
    pub yaw: f32,
    pub pitch: f32,
    pub speed: f32,
    pub phase: Phase,
    /// Seconds in the phase.
    pub time: f32,
    pub turning: f32,
}

/// The longest a phase is taken to have lasted in a save, seconds.
pub const MAX_PHASE_TIME: f32 = 3600.0;

fn wrap_pi(a: f32) -> f32 {
    let t = std::f32::consts::TAU;
    (a + std::f32::consts::PI).rem_euclid(t) - std::f32::consts::PI
}

fn unit(yaw: f32) -> Vec2 {
    Vec2::new(yaw.cos(), yaw.sin())
}

impl Flier {
    /// A flier standing at `pos` facing `yaw`.
    pub fn new(pos: Vec3, yaw: f32, speeds: FlightSpeeds) -> Flier {
        Flier {
            pos,
            yaw,
            pitch: 0.0,
            speed: 0.0,
            phase: Phase::Grounded,
            time: 0.0,
            turning: 0.0,
            begun: false,
            touch_down: None,
            perch: false,
            inbound: false,
            look: None,
            raised: false,
            speeds: speeds.sanitized(),
        }
    }

    /// A flier standing at `pos` as `state` says (a save's): what is not
    /// a number a flier can have (a hostile save's `NaN`, a speed beyond
    /// [`MAX_SPEED`], a pitch beyond [`MAX_PITCH`]) is cut to what it
    /// can. A landing that was under way is taken up again as a flight:
    /// the order that sent it down flies the approach again.
    pub fn resume(pos: Vec3, speeds: FlightSpeeds, state: FlierState) -> Flier {
        let fin = |v: f32, lo: f32, hi: f32| if v.is_finite() { v.clamp(lo, hi) } else { 0.0 };
        let mut f = Flier::new(pos, fin(state.yaw, -1e4, 1e4), speeds);
        f.yaw = wrap_pi(f.yaw);
        f.pitch = fin(state.pitch, -MAX_PITCH, MAX_PITCH);
        f.speed = fin(state.speed, 0.0, f.speeds.fast);
        f.time = fin(state.time, 0.0, MAX_PHASE_TIME);
        f.turning = fin(state.turning, -MAX_TURN, MAX_TURN);
        f.phase = match state.phase {
            // The approach and the touch-down are not kept: the order
            // that sent it down sends it again.
            Phase::Landing => Phase::Flying,
            p => p,
        };
        if f.phase == Phase::Grounded {
            f.speed = 0.0;
            f.pitch = 0.0;
        }
        f
    }

    /// What it keeps, for a save ([`Flier::resume`]).
    pub fn state(&self) -> FlierState {
        FlierState {
            yaw: self.yaw,
            pitch: self.pitch,
            speed: self.speed,
            phase: self.phase,
            time: self.time,
            turning: self.turning,
        }
    }

    /// Its velocity, units a second (zero on the ground).
    pub fn velocity(&self) -> Vec3 {
        if self.phase == Phase::Grounded {
            return Vec3::ZERO;
        }
        let h = unit(self.yaw) * self.ground_speed();
        h.extend(self.climb())
    }

    pub fn pos(&self) -> Vec3 {
        self.pos
    }

    /// Heading, radians counter-clockwise from +x.
    pub fn yaw(&self) -> f32 {
        self.yaw
    }

    /// Radians the nose is above the horizon.
    pub fn pitch(&self) -> f32 {
        self.pitch
    }

    /// Speed along the heading, units a second.
    pub fn speed(&self) -> f32 {
        self.speed
    }

    /// Horizontal speed, units a second.
    pub fn ground_speed(&self) -> f32 {
        self.speed * self.pitch.cos()
    }

    /// Vertical speed, units a second (up is positive).
    pub fn climb(&self) -> f32 {
        self.speed * self.pitch.sin()
    }

    /// Radians a second the heading changes at (positive turns left).
    pub fn turning(&self) -> f32 {
        self.turning
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn speeds(&self) -> FlightSpeeds {
        self.speeds
    }

    /// Whether it is off the ground, or leaving it.
    pub fn airborne(&self) -> bool {
        self.phase != Phase::Grounded
    }

    /// The smallest circle it can fly at the cruise.
    pub fn turn_radius(&self) -> f32 {
        self.speeds.cruise / self.speeds.turn.max(0.01)
    }

    /// Whether its landing order is to a perch: the place is a point to
    /// come to by the order's heading, at its height, and nowhere else.
    pub fn set_perch(&mut self, perch: bool) {
        self.perch = perch;
    }

    /// What it faces while it hovers over its place, if not the place
    /// itself. Not part of [`FlierState`]: the game says it each frame.
    pub fn look_at(&mut self, look: Option<Vec3>) {
        self.look = look.filter(|p| p.is_finite());
    }

    /// Whether it hangs over `at`: hovering, stopped on it.
    pub fn hangs_over(&self, at: Vec3) -> bool {
        let off = self.pos - at;
        self.phase == Phase::Hovering
            && off.truncate().length() <= HOVER_REACH * 2.0
            // Its clearance may hold it above a place on the ground.
            && (off.z.abs() <= HOVER_REACH
                || self.raised && (0.0..=MIN_CLEARANCE + HOVER_REACH).contains(&off.z))
    }

    /// Puts it down at `pos` facing `yaw`, on the ground.
    pub fn land_at(&mut self, pos: Vec3, yaw: f32) {
        *self = Flier::new(pos, yaw, self.speeds);
    }

    /// Advances `dt` seconds toward `order`; `ground` gives the terrain's
    /// height under a point (none: the flier's own height is kept as the
    /// floor), `pose` the state of the graph (none: it has none). Returns
    /// the cues for the graph.
    pub fn step(
        &mut self,
        dt: f32,
        order: &Order,
        ground: &dyn Fn(Vec2) -> Option<f32>,
        pose: Option<GraphPose>,
    ) -> Vec<Cue> {
        let mut cues = Vec::new();
        if !dt.is_finite() || dt <= 0.0 {
            return cues;
        }
        let dt = dt.min(0.25);
        // An order that is not a place (a script's `NaN`) is none.
        let order = if order.is_finite() {
            order
        } else {
            &Order::Stay
        };
        self.time += dt;
        let before = self.yaw;
        match self.phase {
            Phase::Grounded => {
                self.speed = 0.0;
                self.pitch = 0.0;
                if wants_flight(order) {
                    self.enter(Phase::TakingOff);
                    cues.push(Cue::TakeOff);
                }
            }
            Phase::TakingOff => self.take_off(dt, order, pose),
            Phase::Flying => self.fly(dt, order, ground, &mut cues),
            Phase::Hovering => self.hover(dt, order, ground, &mut cues),
            Phase::Landing => self.land(dt, ground, pose, &mut cues),
        }
        self.turning = wrap_pi(self.yaw - before) / dt;
        cues
    }

    fn enter(&mut self, phase: Phase) {
        self.phase = phase;
        self.time = 0.0;
    }

    /// The take-off clip lifts the dragon: it gathers forward speed and
    /// climbs at [`TAKE_OFF_CLIMB`], over half a second.
    fn take_off(&mut self, dt: f32, order: &Order, pose: Option<GraphPose>) {
        let ramp = (self.time / 0.5).min(1.0);
        let (forward, climb) = (TAKE_OFF_SPEED * ramp, TAKE_OFF_CLIMB * ramp);
        self.speed = forward.hypot(climb);
        self.pitch = climb.atan2(forward);
        // Lines up on where it is going while it climbs, at the hover's
        // slow turn.
        if let Some(goal) = goal_of(order) {
            self.turn_toward(dt, goal, self.speeds.hover_turn);
        }
        self.advance(dt);
        let done = match pose {
            Some(p) => p == GraphPose::Flight && self.time > 0.2,
            None => self.time >= TAKE_OFF_TIME,
        };
        if done || self.time >= TAKE_OFF_TIMEOUT {
            self.enter(Phase::Flying);
        }
    }

    fn fly(
        &mut self,
        dt: f32,
        order: &Order,
        ground: &dyn Fn(Vec2) -> Option<f32>,
        cues: &mut Vec<Cue>,
    ) {
        let cruise = self.speeds.cruise;
        match *order {
            Order::Circle {
                centre,
                radius,
                clockwise,
            } => {
                let goal = self.circle_goal(centre, radius, clockwise);
                self.steer(dt, goal, cruise, self.speeds.turn, ground);
            }
            Order::FlyTo { goal } => {
                // Arrived, it circles there.
                let near = 2.0 * self.turn_radius();
                let d = (goal.truncate() - self.pos.truncate()).length();
                let goal = if d < near {
                    self.circle_goal(goal, near, false)
                } else {
                    goal
                };
                self.steer(dt, goal, cruise, self.speeds.turn, ground);
            }
            Order::Hover { at } => {
                // Slows for the place, so that it stops over it.
                let d = (at.truncate() - self.pos.truncate()).length();
                // Slow enough to stop over it, and to turn onto it.
                let want = (2.0 * DECELERATION * d)
                    .sqrt()
                    .min(self.speeds.turn * d * 0.9)
                    .clamp(HOVER_SPEED.min(cruise), cruise);
                self.steer(dt, at, want, self.speeds.turn, ground);
                if d <= HOVER_REACH.max(self.speed * self.speed / (2.0 * DECELERATION)) + 64.0
                    && self.speed <= cruise
                {
                    self.enter(Phase::Hovering);
                    cues.push(Cue::HoverStart);
                }
            }
            Order::Stay => {
                // Nothing to fly to: hold where it is.
                self.enter(Phase::Hovering);
                cues.push(Cue::HoverStart);
            }
            Order::Land { at, heading } => {
                self.approach_landing(dt, at, heading, ground, cues);
            }
        }
    }

    /// The point of the circle a little ahead of the flier.
    fn circle_goal(&self, centre: Vec3, radius: f32, clockwise: bool) -> Vec3 {
        let radius = radius.max(self.turn_radius());
        let from = self.pos.truncate() - centre.truncate();
        let at = if from.length_squared() < 1.0 {
            unit(self.yaw + std::f32::consts::FRAC_PI_2)
        } else {
            from.normalize()
        };
        let ahead = if clockwise { -LOOKAHEAD } else { LOOKAHEAD };
        let (s, c) = ahead.sin_cos();
        let aim = Vec2::new(at.x * c - at.y * s, at.x * s + at.y * c);
        (centre.truncate() + aim * radius).extend(centre.z)
    }

    /// Flies down a line `APPROACH_RADII` turn radii long that ends on the
    /// landing place along the landing heading, and sends the landing cue
    /// once it is on the line, facing along it.
    fn approach_landing(
        &mut self,
        dt: f32,
        at: Vec3,
        heading: f32,
        ground: &dyn Fn(Vec2) -> Option<f32>,
        cues: &mut Vec<Cue>,
    ) {
        let r = self.turn_radius();
        let forward = unit(heading);
        let rel = self.pos.truncate() - at.truncate();
        // Negative before the place, along the heading.
        let along = rel.dot(forward);
        let across = forward.perp_dot(rel).abs();
        if self.perch {
            self.approach_perch(dt, at, heading, along, across, ground, cues);
            return;
        }
        let lined_up = (-(APPROACH_RADII * r)..=-0.5 * r).contains(&along)
            && across < r * 0.6
            && wrap_pi(self.yaw - heading).abs() < 0.6;
        if lined_up {
            self.start_landing(at, heading, false, cues);
            return;
        }
        // Aim at the line a turn radius ahead; past the place, fly out
        // and come round again.
        let aim = if along > -0.5 * r {
            -(APPROACH_RADII * 2.0 * r)
        } else {
            (along + r).min(-0.5 * r)
        };
        let height = at.z + (-aim).max(0.0) * GLIDE.tan();
        let goal = (at.truncate() + forward * aim).extend(height);
        self.steer(dt, goal, self.speeds.cruise, self.speeds.turn, ground);
    }

    fn start_landing(&mut self, at: Vec3, heading: f32, perch: bool, cues: &mut Vec<Cue>) {
        self.touch_down = Some((at, heading, perch));
        self.begun = false;
        self.enter(Phase::Landing);
        cues.push(Cue::Land);
    }

    /// The way onto a perch: out to a point far behind it on its line,
    /// then slowly along the line until the glide may start. One that gets
    /// near without being on the line goes out again, so no flier circles
    /// beside it for ever.
    #[allow(clippy::too_many_arguments)]
    fn approach_perch(
        &mut self,
        dt: f32,
        at: Vec3,
        heading: f32,
        along: f32,
        across: f32,
        ground: &dyn Fn(Vec2) -> Option<f32>,
        cues: &mut Vec<Cue>,
    ) {
        // Room to line up at the speed the line is flown at, also for one
        // whose cruise is slower than that.
        let r = self
            .turn_radius()
            .max(LAND_SPEED / self.speeds.turn.max(0.01));
        let forward = unit(heading);
        if along > -PERCH_SHORT * r {
            self.inbound = false;
        } else if along <= -PERCH_JOIN * r && across < 2.0 * r {
            self.inbound = true;
        }
        let slope = at.z - along * GLIDE.tan();
        if self.inbound
            && along >= -PERCH_ENTRY * r
            && across < PERCH_ACROSS * r
            && wrap_pi(self.yaw - heading).abs() < PERCH_YAW
            && (self.pos.z - slope).abs() < PERCH_HEIGHT
        {
            self.inbound = false;
            self.start_landing(at, heading, true, cues);
            return;
        }
        let (aim, height, want) = if self.inbound {
            (along + r, slope, LAND_SPEED)
        } else {
            let height = at.z + PERCH_JOIN * r * GLIDE.tan();
            (-PERCH_ENTRY * r, height, self.speeds.cruise)
        };
        let goal = (at.truncate() + forward * aim).extend(height);
        self.steer(dt, goal, want, self.speeds.turn, ground);
    }

    /// The glide onto a perch: at the place itself, and it ends there
    /// facing the perch's way, with no slide.
    fn land_on_perch(
        &mut self,
        dt: f32,
        place: Vec3,
        heading: f32,
        pose: Option<GraphPose>,
        cues: &mut Vec<Cue>,
    ) {
        if self.pos != place {
            let to = (place - self.pos).truncate();
            let left = to.length();
            let down = ((place.z - self.pos.z) / left.max(1.0)).atan();
            self.pitch = approach(self.pitch, down, PITCH_RATE * dt);
            let want = (DECELERATION * 0.5 * left)
                .sqrt()
                .clamp(LAND_SPEED * 0.4, LAND_SPEED);
            self.speed = approach(self.speed, want, DECELERATION * dt);
            self.turn_toward(dt, place, self.speeds.turn);
            // There, or past it: on it.
            if left <= (self.speed * dt).max(TOUCH_DOWN_HEIGHT) || to.dot(unit(heading)) <= 0.0 {
                self.pos = place;
            } else {
                self.advance(dt);
            }
            if !self.begun && self.pos.z - place.z <= BEGIN_LAND_HEIGHT {
                self.begun = true;
                cues.push(Cue::BeginLand);
            }
        }
        if self.pos != place {
            return;
        }
        (self.speed, self.pitch) = (0.0, 0.0);
        let delta = wrap_pi(heading - self.yaw);
        self.yaw += delta.clamp(-self.speeds.turn * dt, self.speeds.turn * dt);
        let over = match pose {
            Some(p) => p == GraphPose::Ground && self.time > 0.2,
            None => self.time >= TOUCH_DOWN_TIME,
        };
        let turned = wrap_pi(heading - self.yaw).abs() < 0.01;
        if (over && turned) || self.time >= TOUCH_DOWN_TIMEOUT {
            self.enter(Phase::Grounded);
        }
    }

    fn hover(
        &mut self,
        dt: f32,
        order: &Order,
        ground: &dyn Fn(Vec2) -> Option<f32>,
        cues: &mut Vec<Cue>,
    ) {
        match *order {
            Order::Hover { at } => {
                let to = at - self.pos;
                let d = to.truncate().length();
                let want = if d > HOVER_REACH {
                    (d * 2.0).min(HOVER_SPEED)
                } else {
                    0.0
                };
                let face = self.look.filter(|_| d <= HOVER_REACH).unwrap_or(at);
                self.turn_toward(dt, face, self.speeds.hover_turn);
                self.pitch = approach(self.pitch, 0.0, PITCH_RATE * dt);
                self.speed = approach(self.speed, want, DECELERATION * dt);
                self.advance(dt);
                // Height by itself, so a hover over rising ground holds.
                self.pos.z += (at.z - self.pos.z).clamp(-HOVER_SPEED * dt, HOVER_SPEED * dt);
                self.keep_clear(ground);
            }
            Order::Stay => {
                self.speed = approach(self.speed, 0.0, DECELERATION * dt);
                self.advance(dt);
            }
            _ => {
                self.enter(Phase::Flying);
                cues.push(Cue::HoverToCruise);
            }
        }
    }

    fn land(
        &mut self,
        dt: f32,
        ground: &dyn Fn(Vec2) -> Option<f32>,
        pose: Option<GraphPose>,
        cues: &mut Vec<Cue>,
    ) {
        let (place, heading, perch) = self.touch_down.unwrap_or((self.pos, self.yaw, false));
        if perch {
            self.land_on_perch(dt, place, heading, pose, cues);
            return;
        }
        let floor = |at: Vec3| ground(at.truncate()).unwrap_or(place.z);
        if self.pos.z - floor(self.pos) > TOUCH_DOWN_HEIGHT {
            // Down the glide slope onto the place, along the landing line.
            let height = self.pos.z - floor(self.pos);
            let forward = unit(heading);
            let rel = self.pos.truncate() - place.truncate();
            let to = rel.length();
            let down = -(height / to.max(1.0)).atan();
            self.pitch = approach(self.pitch, down.clamp(-MAX_PITCH, 0.0), PITCH_RATE * dt);
            // Slower as the place nears, to the speed a touch-down starts
            // from.
            let want = (DECELERATION * 0.5 * to)
                .sqrt()
                .clamp(LAND_SPEED * 0.4, LAND_SPEED);
            self.speed = approach(self.speed, want, DECELERATION * dt);
            let aim = (rel.dot(forward) + self.turn_radius() * 0.5).min(0.0);
            let goal = (place.truncate() + forward * aim).extend(place.z);
            self.turn_toward(dt, goal, self.speeds.turn);
            self.advance(dt);
            if !self.begun && self.pos.z - floor(self.pos) <= BEGIN_LAND_HEIGHT {
                self.begun = true;
                cues.push(Cue::BeginLand);
            }
        }
        let z = floor(self.pos);
        if self.pos.z - z <= TOUCH_DOWN_HEIGHT {
            if !self.begun {
                self.begun = true;
                cues.push(Cue::BeginLand);
            }
            // Touched down: the clip slides it to a stop.
            self.pitch = 0.0;
            self.speed = approach(self.speed, 0.0, DECELERATION * dt);
            let delta = wrap_pi(heading - self.yaw);
            self.yaw += delta.clamp(-self.speeds.turn * dt, self.speeds.turn * dt);
            self.advance(dt);
            self.pos.z = floor(self.pos);
            let over = match pose {
                Some(p) => p == GraphPose::Ground && self.time > 0.2,
                None => self.time >= TOUCH_DOWN_TIME,
            };
            if (over && self.speed < 1.0) || self.time >= TOUCH_DOWN_TIMEOUT {
                self.speed = 0.0;
                self.enter(Phase::Grounded);
            }
        }
    }

    /// Turns toward `goal`, climbs or dives to its height, and changes
    /// speed toward `want`.
    fn steer(
        &mut self,
        dt: f32,
        goal: Vec3,
        want: f32,
        turn: f32,
        ground: &dyn Fn(Vec2) -> Option<f32>,
    ) {
        self.turn_toward(dt, goal, turn);
        let d = (goal.truncate() - self.pos.truncate()).length();
        let pitch = (goal.z - self.pos.z)
            .atan2(d.max(self.speed * 0.5).max(1.0))
            .clamp(-MAX_PITCH, MAX_PITCH);
        self.pitch = approach(self.pitch, pitch, PITCH_RATE * dt);
        let rate = if want >= self.speed {
            ACCELERATION
        } else {
            DECELERATION
        };
        self.speed = approach(self.speed, want, rate * dt);
        self.advance(dt);
        self.keep_clear(ground);
    }

    fn turn_toward(&mut self, dt: f32, goal: Vec3, rate: f32) {
        let to = goal.truncate() - self.pos.truncate();
        if to.length_squared() < 1.0 {
            return;
        }
        let want = to.y.atan2(to.x);
        let step = rate * dt;
        self.yaw = wrap_pi(self.yaw + wrap_pi(want - self.yaw).clamp(-step, step));
    }

    fn advance(&mut self, dt: f32) {
        let h = unit(self.yaw) * (self.speed * self.pitch.cos() * dt);
        self.pos += h.extend(self.speed * self.pitch.sin() * dt);
    }

    /// Flies no lower than [`MIN_CLEARANCE`] over the ground.
    fn keep_clear(&mut self, ground: &dyn Fn(Vec2) -> Option<f32>) {
        self.raised = false;
        if let Some(f) = ground(self.pos.truncate()) {
            let low = f + MIN_CLEARANCE;
            if self.pos.z < low {
                self.raised = true;
                self.pos.z = low;
                self.pitch = self.pitch.max(0.0);
            }
        }
    }
}

/// How far ahead on the circle the flier aims, radians.
const LOOKAHEAD: f32 = 0.5;

fn wants_flight(order: &Order) -> bool {
    !matches!(order, Order::Stay | Order::Land { .. })
}

/// The point an order is about, where it has one.
fn goal_of(order: &Order) -> Option<Vec3> {
    match *order {
        Order::Circle { centre, .. } => Some(centre),
        Order::FlyTo { goal } => Some(goal),
        Order::Hover { at } | Order::Land { at, .. } => Some(at),
        Order::Stay => None,
    }
}

/// `value` moved toward `target` by at most `step`.
fn approach(value: f32, target: f32, step: f32) -> f32 {
    value + (target - value).clamp(-step, step)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 30.0;
    const FLAT: &dyn Fn(Vec2) -> Option<f32> = &|_| Some(0.0);

    fn dragon() -> Flier {
        Flier::new(Vec3::ZERO, 0.0, FlightSpeeds::default())
    }

    fn circle() -> Order {
        Order::Circle {
            centre: Vec3::new(0.0, 4000.0, 1800.0),
            radius: 3000.0,
            clockwise: false,
        }
    }

    /// Runs `seconds`, collecting the cues; the graph follows the phase
    /// the way the vanilla one does.
    fn run(f: &mut Flier, order: &Order, seconds: f32) -> Vec<Cue> {
        let mut cues = Vec::new();
        for _ in 0..(seconds / DT) as usize {
            cues.extend(f.step(DT, order, FLAT, None));
        }
        cues
    }

    /// From wherever it is, however it heads, by the graph or without,
    /// a flier told to a perch comes down on it, by its heading, and on
    /// nothing beside it: here the ground is 500 units below the perch.
    #[test]
    fn a_flier_comes_down_on_its_perch_from_anywhere() {
        let at = Vec3::new(3000.0, 0.0, 500.0);
        let eighth = std::f32::consts::FRAC_PI_4;
        let order = Order::Land { at, heading: 1.0 };
        let mut missed = Vec::new();
        for far in [0.0, 300.0, 2000.0, 6000.0, 15_000.0] {
            for k in 0..64 {
                let (bearing, yaw) = ((k / 8) as f32 * eighth, (k % 8) as f32 * eighth);
                let from = at.truncate() + unit(bearing) * far;
                let high = if k % 2 == 0 { 2000.0 } else { 200.0 };
                let mut f = Flier::new(from.extend(high), yaw, FlightSpeeds::default());
                (f.phase, f.speed) = (Phase::Flying, 2000.0);
                f.set_perch(true);
                run(&mut f, &order, 60.0);
                if f.phase() != Phase::Grounded || f.pos() != at || (f.yaw() - 1.0).abs() > 0.01 {
                    missed.push((far, k, f.phase(), f.pos()));
                }
            }
        }
        assert!(missed.is_empty(), "{}: {missed:?}", missed.len());
    }

    /// A modded flier's numbers: slow ones get there too, and absurd
    /// ones leave a finite flier.
    #[test]
    fn slow_and_absurd_fliers_told_to_a_perch() {
        let at = Vec3::new(3000.0, 0.0, 500.0);
        let order = Order::Land { at, heading: 1.0 };
        for (cruise, turn) in [(300.0, 1.5), (900.0, 0.5), (1e30, 1e-38), (1e-30, 30.0)] {
            let speeds = FlightSpeeds {
                cruise,
                turn,
                ..FlightSpeeds::default()
            };
            let mut f = Flier::new(Vec3::new(0.0, 0.0, 800.0), 2.0, speeds);
            f.phase = Phase::Flying;
            f.set_perch(true);
            run(&mut f, &order, 300.0);
            assert!(
                f.pos().is_finite() && f.yaw().is_finite(),
                "{cruise} {turn}"
            );
            if (100.0..5000.0).contains(&cruise) {
                assert_eq!((f.phase(), f.pos()), (Phase::Grounded, at), "{cruise}");
            }
        }
    }

    /// The glide under way ends on the perch whatever it is told then.
    #[test]
    fn a_glide_onto_a_perch_ends_on_it() {
        let at = Vec3::new(0.0, 0.0, 500.0);
        let mut f = Flier::new(
            Vec3::new(-12_000.0, 0.0, 1500.0),
            0.0,
            FlightSpeeds::default(),
        );
        (f.phase, f.speed) = (Phase::Flying, 2000.0);
        f.set_perch(true);
        let order = Order::Land { at, heading: 0.0 };
        while f.phase() != Phase::Landing {
            f.step(DT, &order, FLAT, None);
        }
        f.set_perch(false);
        run(&mut f, &circle(), 20.0);
        assert!(f.phase() != Phase::Landing);
        assert!(
            f.phase() != Phase::Flying || f.pos().z > at.z,
            "{:?}",
            f.pos()
        );
    }

    #[test]
    fn a_grounded_flier_stays_until_asked_to_fly() {
        let mut f = dragon();
        assert!(run(&mut f, &Order::Stay, 2.0).is_empty());
        assert_eq!(
            (f.phase(), f.pos(), f.speed()),
            (Phase::Grounded, Vec3::ZERO, 0.0)
        );
        // Landing orders are no reason to leave the ground either.
        let land = Order::Land {
            at: Vec3::ZERO,
            heading: 0.0,
        };
        assert!(run(&mut f, &land, 1.0).is_empty());
        assert_eq!(f.phase(), Phase::Grounded);
    }

    #[test]
    fn a_flight_order_takes_off_with_the_take_off_event_and_climbs() {
        let mut f = dragon();
        let cues = f.step(DT, &circle(), FLAT, None);
        assert_eq!(cues, vec![Cue::TakeOff]);
        assert_eq!(f.phase(), Phase::TakingOff);
        assert_eq!(Cue::TakeOff.event(), "TakeOff");
        run(&mut f, &circle(), 1.0);
        assert!(f.pos().z > 300.0, "{:?}", f.pos());
        assert!(f.climb() > 0.0);
        // It is still lifting off until the clip ends.
        assert_eq!(f.phase(), Phase::TakingOff);
        run(&mut f, &circle(), TAKE_OFF_TIME);
        assert_eq!(f.phase(), Phase::Flying);
    }

    #[test]
    fn a_take_off_lasts_as_long_as_the_graph_plays_it() {
        let mut f = dragon();
        f.step(DT, &circle(), FLAT, Some(GraphPose::TakeOff));
        for _ in 0..(5.0 / DT) as usize {
            f.step(DT, &circle(), FLAT, Some(GraphPose::TakeOff));
        }
        assert_eq!(f.phase(), Phase::TakingOff);
        f.step(DT, &circle(), FLAT, Some(GraphPose::Flight));
        assert_eq!(f.phase(), Phase::Flying);
    }

    #[test]
    fn a_graph_that_never_flies_does_not_hold_the_take_off_for_ever() {
        let mut f = dragon();
        for _ in 0..((TAKE_OFF_TIMEOUT + 1.0) / DT) as usize {
            f.step(DT, &circle(), FLAT, Some(GraphPose::TakeOff));
        }
        assert_eq!(f.phase(), Phase::Flying);
    }

    #[test]
    fn it_flies_a_circle_at_the_ordered_height() {
        let mut f = dragon();
        run(&mut f, &circle(), 30.0);
        assert_eq!(f.phase(), Phase::Flying);
        let mut seen = Vec::new();
        for _ in 0..(40.0 / DT) as usize {
            f.step(DT, &circle(), FLAT, None);
            seen.push(f.pos());
        }
        let centre = Vec2::new(0.0, 4000.0);
        for p in &seen {
            let r = p.truncate().distance(centre);
            assert!((r - 3000.0).abs() < 450.0, "radius {r} at {p:?}");
            assert!((p.z - 1800.0).abs() < 120.0, "height {} at {p:?}", p.z);
        }
        // It went all the way round, counter-clockwise.
        let angle = |p: &Vec3| (p.truncate() - centre).to_angle();
        let swept: f32 = seen
            .windows(2)
            .map(|w| wrap_pi(angle(&w[1]) - angle(&w[0])))
            .sum();
        assert!(swept > std::f32::consts::TAU, "{swept}");
        assert!((f.speed() - 2000.0).abs() < 50.0, "{}", f.speed());
    }

    #[test]
    fn a_clockwise_circle_goes_the_other_way() {
        let order = Order::Circle {
            centre: Vec3::new(0.0, 4000.0, 1800.0),
            radius: 3000.0,
            clockwise: true,
        };
        let mut f = dragon();
        run(&mut f, &order, 30.0);
        let centre = Vec2::new(0.0, 4000.0);
        let a0 = (f.pos().truncate() - centre).to_angle();
        run(&mut f, &order, 2.0);
        let a1 = (f.pos().truncate() - centre).to_angle();
        assert!(wrap_pi(a1 - a0) < 0.0, "{a0} -> {a1}");
        assert!(f.turning() < 0.0);
    }

    #[test]
    fn a_circle_is_no_tighter_than_the_turn_rate_allows() {
        // 2000 units a second turning 90 degrees a second: 2000 / (pi / 2).
        assert!((dragon().turn_radius() - 2000.0 / std::f32::consts::FRAC_PI_2).abs() < 1.0);
        let tight = Order::Circle {
            centre: Vec3::new(0.0, 4000.0, 1800.0),
            radius: 100.0,
            clockwise: false,
        };
        let mut f = dragon();
        run(&mut f, &tight, 40.0);
        let mut worst = f32::MAX;
        for _ in 0..(20.0 / DT) as usize {
            f.step(DT, &tight, FLAT, None);
            worst = worst.min(f.pos().truncate().distance(Vec2::new(0.0, 4000.0)));
        }
        // It circles at the radius it can fly, not the one it was asked.
        assert!(worst > 900.0, "{worst}");
    }

    #[test]
    fn the_turn_rate_limits_how_fast_the_heading_changes() {
        let mut f = dragon();
        run(&mut f, &circle(), 8.0);
        let mut worst = 0.0f32;
        for _ in 0..(20.0 / DT) as usize {
            f.step(DT, &circle(), FLAT, None);
            worst = worst.max(f.turning().abs());
        }
        assert!(worst <= std::f32::consts::FRAC_PI_2 + 1e-3, "{worst}");
    }

    #[test]
    fn it_never_flies_below_its_clearance() {
        // Rising ground under a flight at a fixed height.
        let hill: &dyn Fn(Vec2) -> Option<f32> = &|p| Some((p.x * 0.25).max(0.0));
        let order = Order::FlyTo {
            goal: Vec3::new(6000.0, 0.0, 200.0),
        };
        let mut f = Flier::new(Vec3::new(0.0, 0.0, 600.0), 0.0, FlightSpeeds::default());
        f.phase = Phase::Flying;
        f.speed = 2000.0;
        for _ in 0..(6.0 / DT) as usize {
            f.step(DT, &order, hill, None);
            let under = hill(f.pos().truncate()).unwrap();
            assert!(
                f.pos().z >= under + MIN_CLEARANCE - 1.0,
                "{:?} over {under}",
                f.pos()
            );
        }
    }

    #[test]
    fn a_hover_order_stops_over_the_place_and_sends_the_hover_event() {
        let mut f = dragon();
        run(&mut f, &circle(), 30.0);
        let at = Vec3::new(500.0, 3000.0, 1800.0);
        let order = Order::Hover { at };
        let cues = run(&mut f, &order, 20.0);
        assert!(cues.contains(&Cue::HoverStart), "{cues:?}");
        assert_eq!(f.phase(), Phase::Hovering);
        assert_eq!(Cue::HoverStart.event(), "HoverStart");
        run(&mut f, &order, 15.0);
        assert!(f.pos().distance(at) < 150.0, "{:?}", f.pos());
        assert!(f.speed() < 5.0, "{}", f.speed());
    }

    /// A hover at no height over a place on the ground is held at the
    /// clearance: that is as near as it gets.
    #[test]
    fn a_hover_held_up_by_its_clearance_hangs_over_its_place() {
        let flat: &dyn Fn(Vec2) -> Option<f32> = &|_| Some(0.0);
        let at = Vec3::new(500.0, 3000.0, 0.0);
        let mut f = Flier::new(Vec3::new(0.0, 0.0, 900.0), 0.0, FlightSpeeds::default());
        f.phase = Phase::Flying;
        for _ in 0..(40.0 / DT) as usize {
            f.step(DT, &Order::Hover { at }, flat, None);
        }
        assert!(f.hangs_over(at), "{:?}", f.pos());
        assert!(!f.hangs_over(at + Vec3::X * 1000.0));
        assert!(!f.hangs_over(at + Vec3::Z * 2000.0), "still below");
        // Still coming down on a place in the air, it is not there yet.
        let up = Vec3::new(500.0, 3000.0, 1200.0);
        let mut f = Flier::new(
            Vec3::new(500.0, 3000.0, 1590.0),
            0.0,
            FlightSpeeds::default(),
        );
        f.phase = Phase::Hovering;
        f.step(DT, &Order::Hover { at: up }, flat, None);
        assert!(!f.hangs_over(up), "{:?}", f.pos());
    }

    #[test]
    fn a_hovering_flier_turns_at_the_hover_rate() {
        let at = Vec3::new(0.0, 4000.0, 1800.0);
        let mut f = dragon();
        run(&mut f, &Order::Hover { at }, 30.0);
        assert_eq!(f.phase(), Phase::Hovering);
        // Asked to face the other way, it turns no faster than 0.8.
        let mut worst = 0.0f32;
        let far = Order::Hover {
            at: Vec3::new(0.0, -4000.0, 1800.0),
        };
        for _ in 0..(2.0 / DT) as usize {
            f.step(DT, &far, FLAT, None);
            worst = worst.max(f.turning().abs());
        }
        assert!(worst <= 0.8 + 1e-3, "{worst}");
    }

    #[test]
    fn another_order_ends_the_hover_with_the_cruise_event() {
        let mut f = dragon();
        let at = Vec3::new(0.0, 4000.0, 1800.0);
        run(&mut f, &Order::Hover { at }, 30.0);
        assert_eq!(f.phase(), Phase::Hovering);
        let cues = f.step(DT, &circle(), FLAT, None);
        assert_eq!(cues, vec![Cue::HoverToCruise]);
        assert_eq!(f.phase(), Phase::Flying);
        assert_eq!(Cue::HoverToCruise.event(), "HoverToCruise");
    }

    #[test]
    fn it_lands_on_the_place_facing_the_heading() {
        let mut f = dragon();
        run(&mut f, &circle(), 30.0);
        let place = Vec3::new(1000.0, 1000.0, 0.0);
        let heading = 0.5;
        let land = Order::Land { at: place, heading };
        let mut cues = Vec::new();
        let mut phases = vec![f.phase()];
        for _ in 0..(120.0 / DT) as usize {
            cues.extend(f.step(DT, &land, FLAT, None));
            if phases.last() != Some(&f.phase()) {
                phases.push(f.phase());
            }
            if f.phase() == Phase::Grounded {
                break;
            }
        }
        assert_eq!(phases, vec![Phase::Flying, Phase::Landing, Phase::Grounded]);
        assert_eq!(cues, vec![Cue::Land, Cue::BeginLand]);
        assert_eq!(Cue::Land.event(), "FlyStopDefault");
        assert_eq!(Cue::BeginLand.event(), "BeginLand");
        assert!(
            f.pos().truncate().distance(place.truncate()) < 400.0,
            "{:?}",
            f.pos()
        );
        assert!(f.pos().z.abs() < 1.0);
        assert!(wrap_pi(f.yaw() - heading).abs() < 0.1, "{}", f.yaw());
        assert_eq!(f.speed(), 0.0);
    }

    #[test]
    fn it_does_not_land_before_it_is_lined_up() {
        let mut f = dragon();
        run(&mut f, &circle(), 30.0);
        let land = Order::Land {
            at: Vec3::new(20000.0, 0.0, 0.0),
            heading: 0.0,
        };
        let cues = run(&mut f, &land, 3.0);
        assert!(cues.is_empty(), "{cues:?}");
        assert_eq!(f.phase(), Phase::Flying);
    }

    #[test]
    fn a_landing_lasts_as_long_as_the_graph_plays_it() {
        let mut f = dragon();
        run(&mut f, &circle(), 30.0);
        let land = Order::Land {
            at: Vec3::new(1000.0, 1000.0, 0.0),
            heading: 0.5,
        };
        // The graph stays in its land state: the dragon stays down on the
        // ground, not yet grounded.
        for _ in 0..(120.0 / DT) as usize {
            f.step(DT, &land, FLAT, Some(GraphPose::Land));
            if f.pos().z < 1.0 && f.speed() < 1.0 {
                break;
            }
        }
        for _ in 0..(3.0 / DT) as usize {
            f.step(DT, &land, FLAT, Some(GraphPose::Land));
        }
        assert_eq!(f.phase(), Phase::Landing);
        f.step(DT, &land, FLAT, Some(GraphPose::Ground));
        assert_eq!(f.phase(), Phase::Grounded);
    }

    #[test]
    fn it_lands_on_rising_ground() {
        let slope: &dyn Fn(Vec2) -> Option<f32> = &|p| Some(p.x * 0.05);
        let mut f = dragon();
        let order = circle();
        for _ in 0..(30.0 / DT) as usize {
            f.step(DT, &order, slope, None);
        }
        let place = Vec3::new(2000.0, 0.0, 100.0);
        let land = Order::Land {
            at: place,
            heading: 0.0,
        };
        for _ in 0..(120.0 / DT) as usize {
            f.step(DT, &land, slope, None);
            if f.phase() == Phase::Grounded {
                break;
            }
        }
        assert_eq!(f.phase(), Phase::Grounded);
        let under = slope(f.pos().truncate()).unwrap();
        assert!((f.pos().z - under).abs() < 1.0);
    }

    #[test]
    fn a_hostile_step_is_ignored() {
        let mut f = dragon();
        assert!(f.step(f32::NAN, &circle(), FLAT, None).is_empty());
        assert!(f.step(-1.0, &circle(), FLAT, None).is_empty());
        assert!(f.step(f32::INFINITY, &circle(), FLAT, None).is_empty());
        assert_eq!(f.phase(), Phase::Grounded);
        // A long frame is cut short, not integrated whole.
        f.step(100.0, &circle(), FLAT, None);
        assert!(f.pos().length() < 1000.0);
    }

    #[test]
    fn hostile_speeds_and_orders_leave_a_finite_flier() {
        // A record's speeds that are not numbers are the dragon's.
        let bad = FlightSpeeds {
            cruise: f32::NAN,
            fast: -1.0,
            turn: 0.0,
            hover_turn: f32::INFINITY,
        };
        let mut f = Flier::new(Vec3::ZERO, 0.0, bad);
        assert_eq!(f.speeds(), FlightSpeeds::default());
        let huge = FlightSpeeds {
            cruise: 1e30,
            fast: 1e30,
            turn: 1e30,
            hover_turn: 1e30,
        }
        .sanitized();
        assert_eq!((huge.cruise, huge.turn), (MAX_SPEED, MAX_TURN));
        // An order with a `NaN` is no order: a grounded flier stays.
        for order in [
            Order::Circle {
                centre: Vec3::new(f32::NAN, 0.0, 0.0),
                radius: 1000.0,
                clockwise: false,
            },
            Order::FlyTo {
                goal: Vec3::new(0.0, f32::INFINITY, 0.0),
            },
            Order::Land {
                at: Vec3::ZERO,
                heading: f32::NAN,
            },
        ] {
            assert!(f.step(DT, &order, FLAT, None).is_empty());
            assert_eq!(f.phase(), Phase::Grounded);
        }
        // Nor does one that already flies go to `NaN`.
        run(&mut f, &circle(), 10.0);
        f.step(
            DT,
            &Order::Hover {
                at: Vec3::new(f32::NAN, 0.0, 0.0),
            },
            FLAT,
            None,
        );
        assert!(f.pos().is_finite() && f.yaw().is_finite() && f.speed().is_finite());
    }

    #[test]
    fn put_down_it_is_grounded_again() {
        let mut f = dragon();
        run(&mut f, &circle(), 30.0);
        f.land_at(Vec3::new(5.0, 5.0, 0.0), 1.0);
        assert_eq!((f.phase(), f.speed()), (Phase::Grounded, 0.0));
        assert!(!f.airborne());
    }

    #[test]
    fn a_flier_is_resumed_as_it_was_saved() {
        let mut f = dragon();
        f.step(DT, &circle(), FLAT, None);
        for _ in 0..(20.0 / DT) as usize {
            f.step(DT, &circle(), FLAT, Some(GraphPose::Flight));
        }
        assert_eq!(f.phase(), Phase::Flying);
        let g = Flier::resume(f.pos(), f.speeds(), f.state());
        assert_eq!(g, f);
        assert!((g.velocity() - f.velocity()).length() < 1e-3);
        assert!(g.velocity().length() > 1000.0);
        // On the ground it has no velocity.
        assert_eq!(dragon().velocity(), Vec3::ZERO);
    }

    #[test]
    fn a_landing_resumes_as_a_flight_and_hostile_numbers_are_cut() {
        let mut state = dragon().state();
        state.phase = Phase::Landing;
        state.speed = f32::NAN;
        state.pitch = 50.0;
        state.yaw = f32::INFINITY;
        state.time = -3.0;
        state.turning = 1e9;
        let f = Flier::resume(Vec3::new(0.0, 0.0, 900.0), FlightSpeeds::default(), state);
        assert_eq!(f.phase(), Phase::Flying);
        assert!(f.speed().is_finite() && f.speed() >= 0.0);
        assert!(f.pitch().abs() <= MAX_PITCH);
        assert!(f.yaw().is_finite());
        assert!(f.turning().abs() <= MAX_TURN);
        state.speed = 1e12;
        state.phase = Phase::Hovering;
        let f = Flier::resume(Vec3::ZERO, FlightSpeeds::default(), state);
        assert!(f.speed() <= f.speeds().fast);
        assert_eq!(f.phase(), Phase::Hovering);
        // One saved standing is standing.
        state.phase = Phase::Grounded;
        state.speed = 800.0;
        let f = Flier::resume(Vec3::ZERO, FlightSpeeds::default(), state);
        assert_eq!((f.speed(), f.pitch()), (0.0, 0.0));
        // Whatever it was, it steps without panic.
        let mut f = f;
        for _ in 0..100 {
            f.step(DT, &circle(), FLAT, None);
        }
        assert!(f.pos().is_finite());
    }

    #[test]
    fn it_lands_at_the_centre_of_the_circle_it_flies() {
        // A perch at the middle of the dragon's orbit: it comes down there
        // whichever way round it is flying, and with or without a known
        // ground.
        const UNKNOWN: &dyn Fn(Vec2) -> Option<f32> = &|_| None;
        for (clockwise, radius, ground) in [
            (false, 3000.0, FLAT),
            (true, 3000.0, FLAT),
            (false, 2500.0, UNKNOWN),
            (true, 2500.0, UNKNOWN),
        ] {
            let place = Vec3::new(3000.0, 0.0, 0.0);
            let mut f = Flier::new(place, 0.0, FlightSpeeds::default());
            let orbit = Order::Circle {
                centre: place + Vec3::Z * 1800.0,
                radius,
                clockwise,
            };
            for _ in 0..(40.0 / DT) as usize {
                f.step(DT, &orbit, ground, None);
            }
            assert_eq!(f.phase(), Phase::Flying);
            let land = Order::Land {
                at: place,
                heading: f.yaw(),
            };
            let mut t = 0.0;
            while f.phase() != Phase::Grounded && t < 120.0 {
                f.step(DT, &land, ground, None);
                t += DT;
            }
            assert_eq!(f.phase(), Phase::Grounded, "{clockwise} {radius}: {f:?}");
            assert!(f.pos().truncate().distance(place.truncate()) < 400.0);
        }
    }

    #[test]
    fn a_slow_flier_hovers() {
        let s = FlightSpeeds {
            cruise: 200.0,
            fast: 400.0,
            ..FlightSpeeds::default()
        };
        let mut f = Flier::new(Vec3::ZERO, 0.0, s);
        let order = Order::Hover {
            at: Vec3::new(3000.0, 0.0, 800.0),
        };
        for _ in 0..2000 {
            f.step(0.05, &order, FLAT, None);
        }
    }
}
