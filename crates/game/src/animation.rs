//! The AI's actors played through their behavior graphs
//! ([`sky_hkx::graph`]): each actor runs an [`Animator`], which turns what
//! the AI does (where it moves, how it turns, the furniture it uses) into
//! the graph's variables and events, and hands the renderer the clips the
//! graph plays ([`ClipMix`]).
//!
//! # Driving the graphs
//!
//! The variables and events are the ones the vanilla graphs read (as the
//! community's behavior editors list them); the creatures' graphs read
//! the same ones as the human graph (checked on every vanilla race's
//! project), but for the name of the sampled speed:
//!
//! * `Speed` and the sampled speed ([`SPEED_VARIABLES`]: `SpeedSampled`,
//!   the draugr's and others' `SampledSpeed`, the horse's
//!   `HorseSpeedSampled`): horizontal speed in units per second.
//!   The movement blends place each clip at its root speed (the walk at
//!   about 82 units/s), so a clip plays where the actor's speed matches it
//!   and the feet do not slide.
//! * `Direction`: where the actor moves relative to where it faces, a
//!   fraction of a turn clockwise (0 forward, 0.25 right, 0.5 back).
//! * `TurnDelta`: the turn under way in degrees, negative to the right,
//!   with `turnLeft` / `turnRight` / `turnStop` while standing.
//! * `moveStart` / `moveStop` when the actor starts and stops moving.
//!   The gait events follow `moveStart`, and again when the gait
//!   changes, sent each update until a state takes them (or for
//!   [`GAIT_WINDOW`]: the machines that take them are only entered once
//!   `moveStart` is taken): `SprintStop` (the actor does not sprint; the
//!   horse's locomotion machine starts in its sprint), and `walkStart`
//!   or `runStart`, running above [`RUN_SPEED`] (the falmer's machine
//!   starts in its run, the wolf's in its walk).
//! * A new actor is not turning: it is sent `turnStop` the same way (the
//!   netch's standing machine starts from `iSyncTurnState` in its turn).
//! * `iDirectionForward` is 1 while the actor moves within a quarter
//!   turn of its facing, else 0 (the dragon's ground locomotion starts
//!   from it in its forward or its backward walk).
//! * `i1stPerson` is 0: the root behavior starts in first person.
//! * Furniture: the enter event for the marker ([`furniture_events`]) when
//!   the actor takes its pose, the exit event when it leaves. The enter
//!   and exit clips then chain through their triggers (the project's
//!   animation data). Getting up, the actor is [`Animator::busy`] until
//!   the exit clip raises `IdleFurnitureExit`: the AI holds it there (it
//!   does not walk off in the exit clip). A walking actor on a marker whose
//!   enter event its graph cannot take from the walk (a horse at its
//!   cart) is sent `moveStop` and stands.
//! * `moveStart` and `moveStop` are sent again each update until a state
//!   takes them: one that arrives while the graph is still fading back
//!   into its locomotion machine would otherwise be lost, and the actor
//!   would glide in its idle.
//! * An actor that takes its pose where it already stood (it loaded on
//!   the marker: its first update, or its feet within [`INSTANT_REACH`]
//!   of where they were) is sent the marker's `...EnterInstant` event
//!   instead ([`PoseEvents::instant`]), when the graph has it: it is
//!   seated at once, without the enter clip. When no state takes it (the
//!   vanilla human graph has these events, but no state takes them from
//!   standing) the enter event follows on the next update.
//!
//! # Flying
//!
//! A flying actor (a dragon in the air, [`crate::flight`]) is told how it
//! flies with [`Animator::set_flight`] instead of walking: its graph is
//! sent the events of its flight ([`sky_ai::Cue`]: `TakeOff`,
//! `HoverStart`, `FlyStopDefault`...) through [`Animator::send_event`],
//! and is given its speed along the heading (`Speed`), the turn under way
//! in degrees a second (`TurnDelta`), the nose's pitch in degrees
//! (`Pitch`) and its climb. It takes no walking events, no pace and no
//! turns in place; [`Animator::flight_pose`] says which phase the graph
//! is in (`ST_Ground`, `ST_TakeOff`, `ST_Flight`, `ST_Hover`,
//! `ST_Land`), for the flier to wait for its clips.
//!
//! # Root motion
//!
//! The furniture enter and exit clips move the actor's root (a chair's
//! enter steps back and turns onto the seat; a bed's exit stands up
//! beside it). The animation data gives each clip's root motion
//! ([`crate::root_motion`]); the AI puts the actor on the marker at once,
//! so the animator draws it where the clip has it instead
//! ([`Animator::placement`]):
//!
//! * entering, the first clip with root motion that starts after the
//!   enter event is placed so that it ends on the marker: the actor is
//!   drawn where the clip is, relative to where it ends, and is
//!   [`Animator::busy`] (the AI holds it) until that clip is over;
//! * getting up, the first such clip after the exit event is placed from
//!   the marker, and where it ends is where the actor stands once up
//!   ([`Animator::take_landing`]: the AI moves it there and it walks off
//!   from there).
//!
//! Further clips with root motion in the same sequence play in place.
//!
//! An attack ([`is_attack_event`], sent through [`Animator::send_event`])
//! that the graph takes moves the actor by the root motion of the clips
//! that start after it, the heaviest of them each update
//! ([`root_motion::Follower`]), until the graph raises `attackStop`
//! (`bashStop` for a bash), takes `staggerStart`, or [`LUNGE_TIMEOUT`]: a
//! power attack's lunge. Under a bone switch only what weighs the root
//! bone counts ([`root_motion::on_root`]).
//! Clips under a blend by the actor's own speed
//! ([`ClipSample::paced`]) add nothing. The host takes it ([`Animator::take_root_motion`]) and
//! moves the actor through the collision.
//!
//! # Locomotion pace
//!
//! The graph is asked for the speed the actor's gait calls for (the
//! `Speed` variables, [`SPEED_VARIABLES`]), and its clips are the
//! authority on how fast the feet go: [`Animator::pace`] is the speed
//! over the ground (ahead, back or sideways) of the root motion of the clips it plays (each clip's
//! speed at its time, weighted by its weight on the root bone). While a
//! walking actor has one, the AI moves it at that pace instead of its
//! gait's (`sky_ai::Ai::set_pace`), so the feet do not slide: a wolf's
//! clips move it at 52 and 211 units a second where the movement type
//! every actor uses asks for 80 and 370. The pace stands aside for
//! attacks (their lunge), furniture and getting up, for clips without
//! motion data, and for a graph whose clips do not move a walking actor
//! within [`PACE_GRACE`] seconds (the storm atronach's idle). Turning in
//! place and the glide to a stop are not driven by root motion.
//!
//! Unverified choices: moving the actor by the pace of its clips (the
//! original may drive locomotion from the movement type's speeds and
//! pace the clips to them; the animation data and the movement types
//! disagree for the creatures, which this follows the clips on),
//! [`MIN_PACE`] and [`PACE_GRACE`], the start and stop speeds ([`START_SPEED`],
//! [`STOP_SPEED`]), the turn threshold ([`TURN_RATE`]), sending the
//! turn rate as `TurnDelta`, [`INSTANT_REACH`], and placing only the
//! first clip of an enter or exit sequence by its root motion (the
//! original moves the actor by every clip's), and taking an attack's
//! window from its event to `attackStop` for its root motion, and leaving
//! out the clips placed by the actor's speed. TODO(unverified): how the
//! original tells that a clip drives the actor (the Creation Kit wiki's
//! List of Animation Variables names `bAnimationDriven`, which the graphs'
//! modifiers set and nothing here reads).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use glam::Vec3;
use sky_ai::furniture::{MarkerUse, Side};
use sky_hkx::graph::{ClipSample, Instance, Project};

use crate::anim_objects::Held;
use crate::combat::killmove::{PAIR_END, PAIR_STOP, pair_end};
use crate::root_motion::{self, Follower, Offset};
use sky_render::ClipMix;
use sky_vfs::Vfs;

/// A behavior project by path (`meshes/...`, normalised); `None` when it
/// cannot be read.
pub type ProjectSource = Arc<dyn Fn(&str) -> Option<Arc<Project>> + Send + Sync>;

/// Projects read from `vfs`, kept once read (an actor project is a few
/// megabytes and the game has a few dozen), and shared with the renderer
/// ([`Project::load_shared`]).
pub fn vfs_projects(vfs: Arc<Vfs>) -> ProjectSource {
    let cache: Mutex<HashMap<String, Option<Arc<Project>>>> = Mutex::new(HashMap::new());
    Arc::new(move |path: &str| {
        let key = sky_vfs::normalize_path(path);
        if let Some(p) = cache.lock().ok()?.get(&key) {
            return p.clone();
        }
        let read = |p: &str| vfs.read(p).ok().map(|b| b.to_vec());
        let p = Project::load_shared(&key, &read).ok();
        if let Ok(mut c) = cache.lock() {
            c.insert(key, p.clone());
        }
        p
    })
}

/// The graph variable the body morph expressions read: the human graphs
/// set `bodyMorphWeight = clamp(1 - 2 * weapAdj, 0, 1)` (the weight of
/// the additive `mt_idle_skinny`) and `bodyMorphMuscular =
/// clamp(2 * weapAdj, 0, 1)` (`mt_idlemuscularoffset`): a cross-fade over
/// `weapAdj` 0 to 0.5, so the variable is half the body weight (0..=1).
/// TODO(unverified): the engine's value for it (the name suggests a
/// weapon adjustment); the half-weight reading is the one that makes the
/// two expressions a cross-fade across the weight range.
pub const BODY_WEIGHT_VARIABLE: &str = "weapAdj";
/// The build of an actor whose weight is not known: half way between
/// skinny and muscular.
pub const DEFAULT_BODY_WEIGHT: f32 = 0.5;
/// Above this speed (units/s) a standing actor starts moving.
pub const START_SPEED: f32 = 10.0;
/// Below this speed a moving actor stops.
pub const STOP_SPEED: f32 = 4.0;
/// A standing actor turning faster than this (radians per second) plays
/// its turn.
pub const TURN_RATE: f32 = 0.6;
/// The event the human furniture exit clips raise at their end (an
/// annotation of every vanilla exit clip, chairs, beds, bedrolls, walls).
pub const EXIT_DONE: &str = "IdleFurnitureExit";
/// The event the graph raises as it stands up from furniture, after
/// [`EXIT_DONE`] where the exit clip raises that. The exits of the smelter
/// and the grain mill raise only this, and the sawmill's clip ends in it
/// with nobody asking.
pub const GRAPH_UP: &str = "IdleChairGetUp";
/// Longest wait for [`EXIT_DONE`] once the exit event is taken (the
/// longest vanilla exit, a bedroll's, raises it after about 8 s); twice
/// this from the exit asked for. Past it the graph starts over standing.
pub const EXIT_TIMEOUT: f32 = 12.0;
/// Seconds an exit must have been asked for before a graph that stands,
/// or has its weapon out, is taken not to be doing it: an enter event
/// sent just before is taken by then.
pub const EXIT_UNHEARD: f32 = 0.5;
/// Takes a graph out of a pose at once, with no exit clip: the way out of
/// furniture the idle tree has no exit for (the executionee's block).
pub const DROP_POSE: &str = "IdleForceDefaultState";
/// How far from its marker a furniture clip's root motion may place the
/// body: one exterior cell. Most vanilla clips stay within 200, but
/// Dragonborn's Tel Mithryn float furniture (`idletelvannitower_floatup`
/// and `floatdown`) rides its clip about 2,100 units.
pub const MAX_ROOT_OFFSET: f32 = 4096.0;

/// The state of the vanilla human graph that holds the cart idles.
pub(crate) const CART_STATE: &str = "Cart_State";
/// How the events that bind the arms begin.
const BOUND_OFFSET: &str = "OffsetBoundStanding";
/// The idle event that ends an arm offset (`OffsetStop`, 0008C0A0).
const OFFSET_STOP: &str = "OffsetStop";
/// The vanilla human graph's state of standing, walking and running.
const STANDING_STATE: &str = "MT_Standing_State";
/// Longest wait, once up, for the graph to fade out of the furniture
/// states before a new pose is taken.
pub const SETTLE_TIMEOUT: f32 = 1.0;
/// Seconds the get-up from a ragdoll may last before the animator takes
/// the actor as up (the graph raises [`GET_UP_DONE`] when its clip ends;
/// the vanilla clips are 3.3 to 5.7 seconds long).
pub const GET_UP_TIMEOUT: f32 = 8.0;
/// The event that sends the human graph into its ragdoll state, the one
/// that starts the get-up clip, and the one its clip raises as it ends.
pub const GET_UP_RAGDOLL: &str = "RagdollInstant";
pub const GET_UP_START: &str = "GetUpStart";
pub const GET_UP_DONE: &str = "GetUpExit";
/// The graph variables the horizontal speed goes to: the human graphs'
/// and the creatures' names for it.
pub const SPEED_VARIABLES: [&str; 4] =
    ["Speed", "SpeedSampled", "SampledSpeed", "HorseSpeedSampled"];
/// How long a gait event is sent again until a state takes it (seconds;
/// see the module docs).
pub const GAIT_WINDOW: f32 = 0.5;
/// Above this speed (units/s) a moving actor runs: between the walks
/// (the human's about 82 units/s, the falmer's fastest 176) and the
/// runs (the falmer's slowest 181). Not the game's own rule, which
/// follows the AI's running state.
pub const RUN_SPEED: f32 = 178.0;
/// An actor whose feet moved less than this (units) as it took a pose was
/// already on the marker: it enters it at once.
pub const INSTANT_REACH: f32 = 4.0;
/// How long after an enter or exit event a clip with root motion may
/// start and still be the one that places the actor (seconds).
pub const ROOT_FIND: f32 = 0.5;
/// The weight one clip must have of the pose held to be the one that
/// holds it ([`Animator::new_hold_clip`]).
pub const HOLD_WEIGHT: f32 = 0.9;
/// Longest an enter clip holds the actor (seconds).
pub const ENTER_TIMEOUT: f32 = 10.0;
/// Below this pace (units/s) the clips of an actor that is walking are
/// taken as not moving it.
pub const MIN_PACE: f32 = 5.0;
/// Seconds an actor that is walking may play clips below [`MIN_PACE`]
/// (its walk fading in) before they are no longer trusted to move it:
/// a graph without walk clips (the storm atronach's, which glides in its
/// idle) is then left to the AI's speed.
pub const PACE_GRACE: f32 = 1.0;
/// Longest an attack's clips move the actor by their root motion, from
/// the attack event (seconds; the longest vanilla power attacks last
/// about two).
pub const LUNGE_TIMEOUT: f32 = 3.0;

/// Whether a graph event starts an attack whose clips move the actor by
/// their root motion (see [`Animator::take_root_motion`]): the swings and
/// power attacks (`attackStart`, `attackPowerStartForward`, the
/// creatures' `attackStart_Bite`...) and bashes; not `attackRelease` or
/// `attackStop`, nor the bow's draw.
pub fn is_attack_event(event: &str) -> bool {
    let e = event.to_ascii_lowercase();
    (e.starts_with("attack") && e != "attackrelease" && !e.starts_with("attackstop"))
        || e.starts_with("bash")
}

/// What the clip's bone weights give the root bone: 1 with none.
fn on_root_bone(p: &Project, c: &ClipSample) -> f32 {
    c.mask
        .map_or(1.0, |m| sky_hkx::graph::bone_weight(p.bone_weights(m), 0))
}

/// The events that take an actor into a pose and out of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoseEvents {
    pub enter: String,
    pub exit: String,
    /// Out in a hurry, when the idle tree has another way for that
    /// ([`Animator::hurry`]).
    pub quick_exit: Option<String>,
    /// Into the pose at once, without the enter clip (for an actor that
    /// is already on the marker).
    pub instant: Option<String>,
}

/// The events that put an actor into the pose for a marker of `kind`
/// entered from `side` (`bedroll`: the furniture is a bedroll) and take
/// it out again; `None` for an idle marker (the actor stands).
pub fn furniture_events(
    kind: MarkerUse,
    side: Side,
    bedroll: bool,
) -> Option<(&'static str, &'static str)> {
    Some(match (kind, bedroll, side) {
        (MarkerUse::Stand, ..) => return None,
        (MarkerUse::Sit, _, Side::Left) => ("IdleChairLeftEnter", "idleChairLeftExit"),
        (MarkerUse::Sit, _, Side::Right) => ("IdleChairRightEnter", "idleChairRightExit"),
        (MarkerUse::Sit, ..) => ("IdleChairFrontEnter", "IdleChairFrontExit"),
        (MarkerUse::Lean, ..) => ("IdleWallLeanStart", "IdleChairExitStart"),
        (MarkerUse::Sleep, false, Side::Right) => ("IdleBedRightEnterStart", "IdleBedExitStart"),
        (MarkerUse::Sleep, false, _) => ("IdleBedLeftEnterStart", "IdleBedExitStart"),
        (MarkerUse::Sleep, true, Side::Right) => ("IdleBedRollRightEnterStart", "IdleBedExitStart"),
        (MarkerUse::Sleep, true, Side::Left) => ("IdleBedRollLeftEnterStart", "IdleBedExitStart"),
        (MarkerUse::Sleep, true, _) => ("IdleBedRollFrontEnterStart", "IdleBedExitStart"),
    })
}

/// The event that puts an actor into the pose of [`furniture_events`] at
/// once (the human graph's `...EnterInstant`).
pub fn instant_event(kind: MarkerUse, side: Side, bedroll: bool) -> Option<&'static str> {
    Some(match (kind, bedroll, side) {
        (MarkerUse::Stand, ..) => return None,
        (MarkerUse::Sit, ..) => "IdleChairEnterInstant",
        (MarkerUse::Lean, ..) => "IdleWallLeanEnterInstant",
        (MarkerUse::Sleep, false, Side::Right) => "IdleBedRightEnterInstant",
        (MarkerUse::Sleep, false, _) => "IdleBedLeftEnterInstant",
        (MarkerUse::Sleep, true, Side::Right) => "IdleBedRollRightEnterInstant",
        (MarkerUse::Sleep, true, Side::Left) => "IdleBedRollLeftEnterInstant",
        (MarkerUse::Sleep, true, _) => "IdleBedRollFrontEnterInstant",
    })
}

/// The pose an actor holds on a marker ([`sky_ai::AiActor::pose`]).
pub type Pose = (MarkerUse, Side, bool);

/// Variable ids of a project, looked up once.
#[derive(Debug, Clone, Copy)]
struct Vars {
    /// [`SPEED_VARIABLES`].
    speed: [Option<u16>; SPEED_VARIABLES.len()],
    direction: Option<u16>,
    turn_delta: Option<u16>,
    /// The event the furniture exit clips raise as they end.
    exit_done: Option<u16>,
    graph_up: Option<u16>,
    move_start: Option<u16>,
    move_stop: Option<u16>,
    sprint_stop: Option<u16>,
    turn_stop: Option<u16>,
    walk_start: Option<u16>,
    run_start: Option<u16>,
    direction_forward: Option<u16>,
    sync_moving: Option<u16>,
    pitch: Option<u16>,
    pitch_delta: Option<u16>,
    move_dir_z: Option<u16>,
}

/// How a flying actor flies ([`Animator::set_flight`]).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FlightFeed {
    /// Speed along its heading, units a second.
    pub speed: f32,
    /// Radians a second the heading changes at, positive turning left.
    pub turn: f32,
    /// Radians the nose is above the horizon.
    pub pitch: f32,
    /// Vertical speed, units a second.
    pub climb: f32,
}

/// The names of the dragon graph's top states, by the phase they are.
const FLIGHT_STATES: [(&str, sky_ai::GraphPose); 5] = [
    ("ST_Ground", sky_ai::GraphPose::Ground),
    ("ST_TakeOff", sky_ai::GraphPose::TakeOff),
    ("ST_Flight", sky_ai::GraphPose::Flight),
    ("ST_Hover", sky_ai::GraphPose::Hover),
    ("ST_Land", sky_ai::GraphPose::Land),
];

/// Getting up from furniture: seconds since the exit event, and whether
/// the graph has raised its exit-done event.
#[derive(Debug, Clone, Copy)]
struct Exit {
    /// The exit event, until a state takes it (sent again each update:
    /// one sent while the graph is still getting into the furniture finds
    /// no state that takes it yet).
    unsent: Option<u16>,
    /// Seconds since a state took the exit event.
    elapsed: f32,
    /// Seconds since the exit was asked for.
    asked: f32,
    done: bool,
    /// The quick exit: its graph is up before the clip is over.
    quick: bool,
    /// The plain exit, until one of the two is taken.
    plain: Option<u16>,
}

/// Which way a root motion clip places the actor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rooting {
    /// Into a pose: the clip ends on the anchor.
    Enter,
    /// Out of one: the clip starts on the anchor.
    Exit,
}

/// An actor placed by its clips' root motion (see the module docs).
#[derive(Debug, Clone, Copy)]
struct Rooted {
    kind: Rooting,
    /// Feet and yaw on the marker.
    anchor: (Vec3, f32),
    /// The animation that places it, once one plays.
    clip: Option<u32>,
    /// Where it is drawn, relative to the anchor.
    offset: Offset,
    /// Seconds since the enter or exit began.
    elapsed: f32,
    /// The clip has ended (an exit keeps its end).
    over: bool,
    /// The AI was given the enter's clip ([`Animator::new_enter_clip`]).
    told: bool,
    /// A quick exit's graph is up before its clip is over: the rest of the
    /// clip's way (from the anchor), and the seconds of [`GLIDE`] gone.
    glide: Option<(Offset, f32)>,
}

/// Seconds a quick exit takes over the rest of its clip's way once its
/// graph is up. TODO(unverified): the port's own, short so that a fighter
/// is soon free.
const GLIDE: f32 = 0.25;

/// Getting up from a ragdoll: the graph is sent into its ragdoll state,
/// then (an update later, so that it has taken the first) into the
/// get-up.
#[derive(Debug, Clone, Copy)]
struct GettingUp {
    /// Updates run since it began: 0 until the ragdoll event is taken,
    /// 1 once the get-up event goes, 2 after.
    sent: u8,
    elapsed: f32,
}

/// One actor's graph (see the module docs).
#[derive(Debug, Clone)]
pub struct Animator {
    /// The idle marker it stands on, and what it plays there.
    pub(crate) marker: Option<crate::marker_idles::MarkerPlay>,
    /// A stagger, a fall or bleeding out took the graph since its marker's
    /// idle started: there is no idle left to take it out of.
    pub(crate) idle_cut: bool,
    project: Arc<Project>,
    instance: Instance,
    /// What the graph has its actor hold ([`crate::anim_objects`]).
    held: Held,
    vars: Vars,
    moving: bool,
    /// The turn being played: -1 right, 1 left, 0 none.
    turning: i8,
    pose: Option<Pose>,
    /// The enter and exit events of the pose held; None: the table's
    /// ([`furniture_events`]).
    pose_events: Option<PoseEvents>,
    /// The events for the next pose taken ([`Animator::set_pose_events`]).
    next_events: Option<PoseEvents>,
    /// Told to hurry since the last update ([`Animator::hurry`]).
    hurried: bool,
    /// Feet and yaw at the last update.
    last: Option<(Vec3, f32)>,
    /// Feet and yaw while it last held a pose.
    posed_at: Option<(Vec3, f32)>,
    /// The animation of the pose clip the AI was last told of
    /// ([`Animator::new_hold_clip`]); forgotten with the pose.
    told_clip: Option<u32>,
    /// Getting up from furniture (see [`Animator::busy`]).
    exit: Option<Exit>,
    /// Seconds since the exit ended while the graph still fades out of
    /// the furniture states (at most [`SETTLE_TIMEOUT`]): a new pose
    /// waits for it.
    settle: Option<f32>,
    /// A move start or stop no state took yet: sent again while it still
    /// holds.
    unsent: Option<u16>,
    /// The arm offset a cart's exit clip asked for, sent again once the
    /// graph is out of the cart state ([`Animator::keep_cart_offset`]).
    cart_offset: Option<u16>,
    /// The clips of the cart state a load found playing: what they ask for
    /// until they are over is of the game left behind
    /// ([`Animator::free_arms`]).
    cart_left: Vec<u32>,
    /// Whether an enter event is sent until a state takes it
    /// ([`Animator::insist_on_enter`]), and the one not taken yet.
    insists: bool,
    /// A shout's events that wait for an update
    /// ([`crate::combat::shout::send_owed`]).
    pub(crate) inhale: crate::combat::shout::Inhale,
    /// Whether it sneaks, and whether the graph was last told it does.
    sneaking: (bool, bool),
    owed_enter: Option<u16>,
    /// Gait events (and the first `turnStop`) not taken yet, with the
    /// seconds left sending them (see the module docs).
    gait: Vec<(u16, f32)>,
    /// Running (above [`RUN_SPEED`]) as of the last gait event.
    running: bool,
    /// Seconds not yet played ([`Animator::advance`]).
    owed: f32,
    /// Placed by root motion (see the module docs).
    rooted: Option<Rooted>,
    /// Where the actor stands once up, until taken
    /// ([`Animator::take_landing`]).
    landing: Option<(Vec3, f32)>,
    /// The animations of the last update's clips.
    playing: Vec<u32>,
    /// The instant event sent with the last update, with the pose's
    /// enter event and where the actor stood: when no state takes it,
    /// the enter event goes out instead.
    instant: Option<(u16, String, (Vec3, f32))>,
    /// An attack under way ([`is_attack_event`]) that the graph took.
    lunge: Option<Lunge>,
    /// The attack or bash event sent and not yet answered, and the answer
    /// to the last one ([`Animator::attack_refused`]).
    attack_sent: Option<u16>,
    attack_taken: Option<bool>,
    follower: Follower,
    /// Getting up from a ragdoll ([`Animator::get_up`]).
    getting_up: Option<GettingUp>,
    /// An arrow or bolt is on the bow ([`nocked_after`]). Not saved: the
    /// graph raises its events again as it plays.
    nocked: bool,
    /// Its side of a killmove's pair ([`Animator::play_pair`]), while a
    /// paired clip plays.
    pair: Option<PairPlay>,
    /// Root motion not yet taken ([`Animator::take_root_motion`]).
    root_step: Offset,
    /// How fast the clips move the actor over the ground ([`Animator::pace`]).
    pace: Option<f32>,
    /// Seconds the clips of a walking actor stayed below [`MIN_PACE`].
    pace_still: f32,
    /// The clips' times at the last update, to measure how far each moved
    /// the root (the graph plays them faster or slower than authored).
    pace_times: Vec<(u32, f32)>,
    /// `pace_times` of the update before.
    pace_last: Vec<(u32, f32)>,
    /// How it flies, while it does ([`Animator::set_flight`]).
    flight: Option<FlightFeed>,
    /// The body build the graph is told ([`Animator::set_body_weight`]).
    body_weight: f32,
    /// In the saddle ([`Animator::set_mounted`]); just put in or out of
    /// it; and the seconds it is still told to finish getting off.
    mounted: bool,
    seating: bool,
    leaving_saddle: f32,
}

/// An attack whose clips may move the actor.
#[derive(Debug, Clone)]
struct Lunge {
    /// Seconds since the graph took it.
    elapsed: f32,
    /// The animations that played before it: its root motion is that of
    /// the clips that start after.
    before: Vec<u32>,
    /// It ends on `bashStop`, not `attackStop`: the swing a bash cut
    /// short raises the latter while the bash plays.
    bash: bool,
}

/// A graph's side of a pair.
#[derive(Debug, Clone, Copy)]
struct PairPlay {
    /// The paired event it was told.
    event: Option<u16>,
    /// The killer's side.
    leads: bool,
    /// Its owner has the weapon or a spell out: so when it began, or told
    /// since. Of [`RAISED`].
    raised: Option<&'static str>,
}

/// The states of the human graphs that hold everything done with the
/// weapon out, and with spells or staves, and the event that brings each
/// back after a pair (the second is taken from anywhere).
const RAISED: [(&str, &str); 2] = [
    ("Weap_Readied_State", "WeapEquip"),
    ("Magic_Behavior_State", "MagicForceEquip"),
];

/// Seconds a graph is told `HorseExitOut` after `HorseExit`.
const SADDLE_EXIT_WINDOW: f32 = 0.5;

impl Animator {
    /// A standing actor; `phase` seconds into its idle so that actors side
    /// by side do not move in step.
    pub fn new(project: Arc<Project>, phase: f32) -> Animator {
        let p = &*project;
        let mut instance = Instance::new(p);
        instance.set_named(p, "i1stPerson", 0.0);
        instance.set_named(p, BODY_WEIGHT_VARIABLE, DEFAULT_BODY_WEIGHT * 0.5);
        let vars = Vars {
            speed: SPEED_VARIABLES.map(|v| p.variable(v)),
            direction: p.variable("Direction"),
            turn_delta: p.variable("TurnDelta"),
            exit_done: p.event(EXIT_DONE),
            graph_up: p.event(GRAPH_UP),
            move_start: p.event("moveStart"),
            move_stop: p.event("moveStop"),
            sprint_stop: p.event("SprintStop"),
            turn_stop: p.event("turnStop"),
            walk_start: p.event("walkStart"),
            run_start: p.event("runStart"),
            direction_forward: p.variable("iDirectionForward"),
            sync_moving: p.variable("iSyncIdleLocomotion"),
            pitch: p.variable("Pitch"),
            pitch_delta: p.variable("PitchDelta"),
            move_dir_z: p.variable("MoveDirZ"),
        };
        instance.update(p, 0.0);
        if phase > 0.0 {
            instance.update(p, phase);
        }
        let mut a = Animator {
            project,
            instance,
            marker: None,
            idle_cut: false,
            held: Held::default(),
            vars,
            moving: false,
            turning: 0,
            sneaking: (false, false),
            pose: None,
            pose_events: None,
            next_events: None,
            hurried: false,
            last: None,
            posed_at: None,
            told_clip: None,
            exit: None,
            settle: None,
            unsent: None,
            cart_offset: None,
            cart_left: Vec::new(),
            insists: false,
            inhale: Default::default(),
            owed_enter: None,
            gait: Vec::new(),
            running: false,
            owed: 0.0,
            rooted: None,
            landing: None,
            playing: Vec::new(),
            instant: None,
            lunge: None,
            attack_sent: None,
            attack_taken: None,
            follower: Follower::default(),
            getting_up: None,
            nocked: false,
            pair: None,
            root_step: Offset::ZERO,
            pace: None,
            pace_still: 0.0,
            pace_times: Vec::new(),
            pace_last: Vec::new(),
            flight: None,
            mounted: false,
            seating: false,
            leaving_saddle: 0.0,
            body_weight: DEFAULT_BODY_WEIGHT,
        };
        a.set_weapon_speeds();
        // Not turning: a standing machine that starts in its turn (the
        // netch's) leaves it.
        a.owe(a.vars.turn_stop);
        a
    }

    /// The events of the next furniture pose taken (the idles the idle
    /// tree picks, [`crate::idles`]), in place of the table's
    /// ([`furniture_events`]). Used once.
    pub fn set_pose_events(&mut self, events: Option<PoseEvents>) {
        self.next_events = events;
    }

    /// The actor fights or flees: a pose it leaves at the next update it
    /// leaves by its quick exit. Told again each frame it holds.
    pub fn hurry(&mut self) {
        self.hurried = true;
    }

    /// The enter and exit events of the pose held.
    pub fn pose_events(&self) -> Option<(&str, &str)> {
        let p = self.pose?;
        match &self.pose_events {
            Some(e) => Some((e.enter.as_str(), e.exit.as_str())),
            None => furniture_events(p.0, p.1, p.2),
        }
    }

    /// Something took the graph out of its furniture states (a stagger):
    /// it holds no pose and has none to get out of.
    pub fn knocked_off(&mut self) {
        self.pose = None;
        self.pose_events = None;
        self.exit = None;
        self.settle = None;
        self.rooted = None;
        self.instant = None;
        self.owed_enter = None;
        self.told_clip = None;
        self.posed_at = None;
        self.held.clear();
    }

    /// The event that takes the pose held at once, if the graph has it.
    fn instant_event(&self) -> Option<String> {
        let p = self.pose?;
        let name = match &self.pose_events {
            Some(e) => e.instant.clone()?,
            None => instant_event(p.0, p.1, p.2)?.to_owned(),
        };
        self.project.event(&name).map(|_| name)
    }

    /// Whether the actor must not be moved: its enter clip moves it onto
    /// the marker ([`ENTER_TIMEOUT`] at most), or it is getting up from
    /// furniture until the exit clip ends (the graph raises
    /// [`EXIT_DONE`], or after [`EXIT_TIMEOUT`]).
    pub fn busy(&self) -> bool {
        self.exit.is_some()
            || self.getting_up.is_some()
            || self
                .rooted
                .is_some_and(|r| r.kind == Rooting::Enter && r.clip.is_some() && !r.over)
    }

    /// Whether nothing else is to move the actor: it is [`Animator::busy`],
    /// it goes the rest of a quick exit's way (it may draw meanwhile), or
    /// its graph plays a side of a paired animation, which goes on
    /// past the killmove that started it.
    pub fn holds_still(&self) -> bool {
        self.busy() || self.rooted.is_some_and(|r| r.glide.is_some()) || self.pair.is_some()
    }

    /// Starts the get-up from a ragdoll: the graph goes into its ragdoll
    /// state and from there into the clip that stands the actor up
    /// ([`GET_UP_RAGDOLL`], [`GET_UP_START`]), held (see
    /// [`Animator::busy`]) until the clip ends ([`GET_UP_DONE`], else
    /// [`GET_UP_TIMEOUT`]). False, and the actor simply stands, when its
    /// graph has no such states (a creature's).
    /// TODO(unverified): the pose matcher that picks the front or the
    /// back clip by how the body lies is not run: both play, blended.
    pub fn get_up(&mut self) -> bool {
        let p = &*self.project;
        if p.event(GET_UP_RAGDOLL).is_none() || p.event(GET_UP_START).is_none() {
            return false;
        }
        // The normal get-up (the other types are a reanimated corpse's
        // and the swimmer's).
        self.held.clear();
        self.instance.set_named(p, "iGetUpType", 1.0);
        self.instance.send_named(p, GET_UP_RAGDOLL);
        self.getting_up = Some(GettingUp {
            sent: 0,
            elapsed: 0.0,
        });
        // Not walking, not turning: it lies, then gets up.
        self.moving = false;
        self.turning = 0;
        self.unsent = None;
        true
    }

    /// Sends a pose's enter event until a state takes it: the player sits
    /// whatever its graph is doing (sheathing, in the air).
    pub fn insist_on_enter(&mut self) {
        self.insists = true;
    }

    /// Whether no state has taken the pose's enter event yet
    /// ([`Animator::insist_on_enter`]).
    pub fn entering(&self) -> bool {
        self.owed_enter.is_some()
    }

    /// Where the actor is drawn while root motion places it (feet and
    /// yaw); `None`: where the AI has it.
    pub fn placement(&self) -> Option<(Vec3, f32)> {
        let r = self.rooted?;
        Some(r.offset.place(r.anchor.0, r.anchor.1))
    }

    /// Where the actor stands, once up from furniture whose exit clip
    /// moved it (the AI should put it there); taken once.
    pub fn take_landing(&mut self) -> Option<(Vec3, f32)> {
        self.landing.take()
    }

    pub fn project(&self) -> &Arc<Project> {
        &self.project
    }

    /// [`Animator::update`] when `due`, with the seconds of the updates
    /// skipped since; else only counts `dt` (a far actor's graph runs
    /// every few frames).
    pub fn advance(
        &mut self,
        feet: Vec3,
        yaw: f32,
        speed: f32,
        pose: Option<Pose>,
        dt: f32,
        due: bool,
    ) {
        self.owed += dt;
        if due {
            let dt = std::mem::take(&mut self.owed);
            self.update(feet, yaw, speed, pose, dt);
        }
    }

    /// The cart exit clips of the vanilla human graph raise
    /// `OffsetBoundStandingStart` or `...CartStart` before their end, while
    /// the graph is still in its cart state, where the arm machines that
    /// take them are not running: the event would be lost and the prisoner
    /// would stand with his hands free. It is sent again once the graph has
    /// left that state. TODO(unverified): how the original carries it over.
    fn keep_cart_offset(&mut self) {
        let p = &*self.project;
        let clips = self.instance.clips();
        self.cart_left
            .retain(|&c| clips.iter().any(|s| s.animation == c));
        let asked = self.instance.raised().iter().copied().find(|&e| {
            let name = p.events.get(usize::from(e));
            let head = name.and_then(|n| n.as_bytes().get(..BOUND_OFFSET.len()));
            head.is_some_and(|h| h.eq_ignore_ascii_case(BOUND_OFFSET.as_bytes()))
        });
        if asked.is_none() && self.cart_offset.is_none() {
            return;
        }
        if let Some(e) = asked
            && !self.cart_left.is_empty()
        {
            self.instance.withdraw(e);
            self.instance.send_named(p, OFFSET_STOP);
            return;
        }
        if self
            .instance
            .active_states(p)
            .iter()
            .any(|s| s == CART_STATE)
        {
            self.cart_offset = asked.or(self.cart_offset);
        } else if let Some(e) = self.cart_offset.take() {
            self.instance.send(e);
        }
    }

    /// What its graph has it hold.
    pub fn held(&self) -> &Held {
        &self.held
    }

    /// Lets go of everything: what the graph was doing is over without it
    /// having said so (a load, a death).
    pub fn drop_held(&mut self) {
        self.held.clear();
    }

    /// Names of the events the graph raised in its last update (clip
    /// triggers such as `FootLeft`).
    pub fn raised_events(&self) -> impl Iterator<Item = &str> + '_ {
        self.instance
            .raised()
            .iter()
            .filter_map(|&e| self.project.events.get(usize::from(e)).map(String::as_str))
    }

    /// Sends a graph event by name (combat: `WeapEquip`, `attackStart`,
    /// `blockStart`...), taken in the next update; false when the graph
    /// has no such event.
    pub fn send_event(&mut self, name: &str) -> bool {
        let p = &*self.project;
        if p.event(name).is_none() {
            return false;
        }
        let cuts = ["staggerStart", "Ragdoll", "bleedOutStart"];
        if cuts.iter().any(|c| name.eq_ignore_ascii_case(c)) && self.instance.would_take(p, name) {
            self.idle_cut = true;
        }
        self.instance.send_named(p, name);
        // These can take the graph out of an idle with no unload event:
        // seen with the woodchopper's on `IdleForceDefaultState` and the
        // drummer's on `staggerStart`, `Ragdoll` and `bleedOutStart` (an
        // essential actor struck down at work). A script may send the
        // unload event itself.
        let ends = [
            DROP_POSE,
            "WeapEquip",
            "weapForceEquip",
            "Magic_Equip",
            "AnimObjectUnequip",
            "staggerStart",
            "Ragdoll",
            "bleedOutStart",
        ];
        if ends.iter().any(|e| name.eq_ignore_ascii_case(e)) {
            self.held.clear();
        }
        if let Some(pair) = &mut self.pair {
            // Its owner puts the weapon away, or takes it out, meanwhile.
            match name.to_ascii_lowercase().as_str() {
                "unequip" => pair.raised = None,
                "weapequip" | "magicweap_forceequip" => pair.raised = Some(RAISED[0].1),
                "magic_equip"
                | "magicforceequip"
                | "magicforceequipleft"
                | "magicforceequipright" => pair.raised = Some(RAISED[1].1),
                _ => {}
            }
        }
        if is_attack_event(name) {
            self.attack_sent = p.event(name);
            self.attack_taken = None;
        }
        true
    }

    /// [`Animator::send_event`] for an idle or event a script asked for:
    /// one that no state takes enters the machine that has a global
    /// wildcard for it (the cart idles, `Instance::enter_global`).
    pub fn play(&mut self, name: &str) -> bool {
        if !self.would_take(name) {
            self.instance.enter_global(&self.project, name);
        }
        self.send_event(name)
    }

    /// [`Animator::play`] of a killmove's paired event, on the killer's
    /// side (`leads`) or the victim's. The killer's graph is told to leave
    /// the pair by the triggers its clips end with ([`pair_end`]), as not
    /// every state leaves by itself; a victim keeps the clip's last pose.
    pub fn play_pair(&mut self, event: &str, leads: bool) {
        self.pair = Some(PairPlay {
            event: self.project.event(event),
            leads,
            raised: self.hands_up(),
        });
        self.play(event);
    }

    /// `event`, just sent, moves its actor by the root motion of the
    /// clips it starts, as an attack's lunge does (an NPC's Whirlwind
    /// Sprint; the player's is moved by
    /// [`sky_physics::Player::dash`]).
    pub(crate) fn follow_root_motion(&mut self, event: &str) {
        self.attack_sent = self.project.event(event);
        self.attack_taken = None;
    }

    /// Ends the lunge of an attack under way: a load left it behind, and
    /// it moves nobody in the game loaded.
    pub fn stop_lunge(&mut self) {
        self.lunge = None;
        self.attack_sent = None;
        self.root_step = Offset::ZERO;
    }

    /// Lets go of the arms a cart's exit or a script bound, or is about to:
    /// a load left the game that did it behind, and nothing in the one
    /// loaded would. Any other arm offset stays.
    pub fn free_arms(&mut self) {
        self.cart_offset = None;
        let states = self.states();
        self.cart_left.clear();
        if states.iter().any(|s| s == CART_STATE) {
            let clips = self.instance.clips();
            self.cart_left.extend(clips.iter().map(|c| c.animation));
        }
        for name in &self.project.events {
            if name.starts_with(BOUND_OFFSET)
                && let Some(e) = self.project.event(name)
            {
                self.instance.withdraw(e);
            }
        }
        // The arms' states: `LeftOffsetBoundStandingCart` and the like.
        if states.iter().any(|s| s.contains(BOUND_OFFSET)) {
            self.send_event(OFFSET_STOP);
        }
    }

    /// Takes a graph playing its side of a pair out of it: the pair broke,
    /// or a save was loaded. A paired event that no update has taken yet
    /// is not played at all.
    pub fn stop_pair(&mut self) {
        let Some(pair) = self.pair else {
            return;
        };
        if let Some(event) = pair.event {
            self.instance.withdraw(event);
        }
        // The dragon's graph leaves by the second, the others by the first.
        self.send_event(PAIR_STOP);
        self.send_event(PAIR_END);
    }

    /// Whether it plays the victim's side of a pair.
    pub fn plays_victim(&self) -> bool {
        self.pair.is_some_and(|p| !p.leads)
    }

    /// The event of [`RAISED`] for what is out.
    pub(crate) fn hands_up(&self) -> Option<&'static str> {
        let states = self.states();
        RAISED
            .iter()
            .find(|(state, _)| states.iter().any(|s| s == state))
            .map(|&(_, event)| event)
    }

    /// After an update of a graph in a pair: the killer's side hears the
    /// end its clips tell, and the pair is over once no paired clip plays.
    /// A weapon that was out and that the pair left sheathed (the rip of
    /// Ildari's heart does) is drawn again: its owner still has it out.
    /// So are spells and staves, which other pairs leave in the weapon's
    /// stance.
    fn follow_pair(&mut self) {
        let Some(pair) = self.pair else {
            return;
        };
        if pair.leads {
            let ends = [PAIR_STOP, PAIR_END].map(|end| {
                self.raised_events()
                    .any(|e| pair_end(e) == Some(end))
                    .then_some(end)
            });
            for end in ends.into_iter().flatten() {
                self.send_event(end);
            }
        }
        let p = &*self.project;
        let paired = self.clips().iter().any(|c| {
            p.animation_path(c.animation)
                .is_some_and(|f| f.to_ascii_lowercase().contains("paired"))
        });
        if !paired {
            self.pair = None;
            if let Some(event) = pair.raised
                && self.hands_up() != Some(event)
            {
                self.send_event(event);
            }
        }
    }

    /// Whether [`Animator::play`] of `name` would be played now.
    pub fn would_play(&self, name: &str) -> bool {
        self.would_take(name) || self.instance.can_enter_global(&self.project, name)
    }

    /// Whether an update since the last attack or bash event sent
    /// ([`is_attack_event`]) left it untaken: the graph would not play it
    /// (drawing, in the air, staggered). False before that update.
    pub fn attack_refused(&self) -> bool {
        self.attack_taken == Some(false)
    }

    /// Whether an update since that event said whether it was taken.
    pub fn attack_answered(&self) -> bool {
        self.attack_taken.is_some()
    }

    /// Sends the move start again with the next update when the actor is
    /// moving: its graph went back to standing on its own (a landing).
    pub fn resume_moving(&mut self) {
        if self.moving {
            self.unsent = self.vars.move_start;
        }
    }

    /// Whether a state took the event `name` in the last update.
    pub fn took(&self, name: &str) -> bool {
        self.project
            .event(name)
            .is_some_and(|e| self.instance.taken().contains(&e))
    }

    /// Whether a state the graph is in would take `name` now.
    pub fn would_take(&self, name: &str) -> bool {
        self.instance.would_take(&self.project, name)
    }

    /// How far the clips of an attack under way moved the actor's root
    /// since the last take, in the frame it faced (`y` forward): the
    /// lunge of a power attack, and how far they turned it (the AI gives
    /// an actor the turn of a side or back attack only). Taken once. Zero
    /// outside attacks: the walk follows the AI's speed (see the module
    /// docs).
    pub fn take_root_motion(&mut self) -> Offset {
        std::mem::take(&mut self.root_step)
    }

    /// Puts the graph in the saddle, or takes it off, at once
    /// (`HorseEnterInstant`; `HorseExit`, then `HorseExitOut`). A graph
    /// without the events stays as it is. TODO(unverified): that the
    /// original plays no mounting animation when a package puts an actor
    /// on its horse.
    pub fn set_mounted(&mut self, on: bool) {
        if on == self.mounted {
            return;
        }
        self.mounted = on;
        let p = &*self.project;
        let sent = if on { "HorseEnterInstant" } else { "HorseExit" };
        if p.event(sent).is_none() {
            return;
        }
        self.instance.send_named(p, sent);
        self.leaving_saddle = if on { 0.0 } else { SADDLE_EXIT_WINDOW };
        // The new states stand: they are told to move afresh, once in.
        self.seating = true;
        self.moving = false;
        self.unsent = None;
        self.gait.clear();
    }

    /// Whether the actor sneaks, told to the graph by the next update.
    /// (The player's graph is told by [`crate::player_graph`].)
    pub fn set_sneaking(&mut self, sneaking: bool) {
        self.sneaking.0 = sneaking;
    }

    /// Tells the graph how the actor flies, or (`None`) that it does not:
    /// a flying actor takes no walking events, no turns in place and no
    /// pace (see the module docs).
    pub fn set_flight(&mut self, feed: Option<FlightFeed>) {
        if feed.is_some() && self.flight.is_none() {
            // What it was doing on foot is over.
            self.moving = false;
            self.turning = 0;
            self.unsent = None;
            self.gait.clear();
        }
        self.flight = feed;
    }

    /// Whether it flies ([`Animator::set_flight`]).
    pub fn flies(&self) -> bool {
        self.flight.is_some()
    }

    /// Which top state of a dragon's graph is playing, for the flier to
    /// wait for the clips of its take-off and landing; `None` for a graph
    /// without them.
    pub fn flight_pose(&self) -> Option<sky_ai::GraphPose> {
        let states = self.states();
        FLIGHT_STATES
            .iter()
            .find(|(name, _)| states.iter().any(|s| s == name))
            .map(|&(_, pose)| pose)
    }

    /// Sets a graph variable by name (`iRightHandType`, `bAttached`...).
    pub fn set_variable(&mut self, name: &str, value: f32) {
        let p = &*self.project;
        self.instance.set_named(p, name, value);
    }

    /// The value of a graph variable by name (diagnostics and tests).
    pub fn variable(&self, name: &str) -> Option<f32> {
        self.project.variable(name).map(|v| self.instance.get(v))
    }

    /// Whether the graph raised `name` in its last update.
    pub fn raised(&self, name: &str) -> bool {
        self.raised_events().any(|e| e.eq_ignore_ascii_case(name))
    }

    /// Whether the graph holds a furniture pose (as last updated).
    pub fn posed(&self) -> bool {
        self.pose.is_some()
    }

    /// The furniture pose the graph holds (as last updated).
    pub fn pose(&self) -> Option<Pose> {
        self.pose
    }

    /// Advances the graph `dt` seconds for an actor now at `feet` facing
    /// `yaw` (radians counter-clockwise from +x), moving at `speed`
    /// (units/s), holding `pose`.
    pub fn update(&mut self, feet: Vec3, yaw: f32, speed: f32, pose: Option<Pose>, dt: f32) {
        let p = &*self.project;
        let first = self.last.is_none();
        let (moved, turned) = match self.last {
            Some((f, y)) => (feet - f, wrap_pi(yaw - y)),
            None => (Vec3::ZERO, 0.0),
        };
        self.last = Some((feet, yaw));

        // Furniture first: an actor taking a pose stops walking. One
        // getting up takes a new pose once the graph has faded out of the
        // old one: a state machine still fading out is not entered
        // afresh (the counter's would resume in its exit state).
        let leaving = self.pose.is_none() && (self.exit.is_some() || self.settle.is_some());
        let hurried = std::mem::take(&mut self.hurried);
        // An enter event no state has taken yet, again.
        if let Some(e) = self.owed_enter {
            self.instance.send(e);
        }
        if pose != self.pose && !(pose.is_some() && leaving) {
            // Where it is drawn as it leaves: the marker, or where its
            // enter clip has it so far.
            let held_at = self.placement().or(self.posed_at);
            let quick = self.pose_events.as_ref().filter(|_| hurried);
            let quick = quick.and_then(|e| e.quick_exit.clone());
            // An enter never taken left the graph off the furniture:
            // there is nothing to get out of.
            if self.owed_enter.take().is_none()
                && let Some((enter, exit)) = self.pose_events()
                && (!self.insists || p.event(enter).is_some())
                && let Some(e) = p.event(exit)
                && self.vars.exit_done.is_some()
            {
                let quick = quick.as_deref().and_then(|q| p.event(q));
                let e = quick.unwrap_or(e);
                if exit == DROP_POSE {
                    // No clip leads out, so nothing would end a wait for one.
                    self.instance.send(e);
                    self.held.clear();
                    self.rooted = None;
                    self.settle = Some(0.0);
                } else {
                    self.exit = Some(Exit {
                        unsent: Some(e),
                        elapsed: 0.0,
                        asked: 0.0,
                        done: false,
                        quick: quick.is_some(),
                        plain: p.event(exit).filter(|_| quick.is_some()),
                    });
                    self.rooted = held_at.map(|anchor| Rooted {
                        kind: Rooting::Exit,
                        anchor,
                        clip: None,
                        offset: Offset::ZERO,
                        elapsed: 0.0,
                        over: false,
                        told: false,
                        glide: None,
                    });
                }
            } else {
                self.rooted = None;
            }
            self.pose_events = match pose {
                Some(_) => self.next_events.take(),
                None => None,
            };
            self.pose = pose;
            self.told_clip = None;
            // A walking actor posed on a marker its walk has no way into (a
            // horse at its cart: its graph has no chair events) stands
            // first: posed, it is told nothing more, and would walk on at a
            // speed of 0 (issue #346).
            if self.moving
                && pose.is_some_and(|(k, ..)| k != MarkerUse::Stand)
                && !self
                    .pose_events()
                    .is_some_and(|(enter, _)| self.instance.would_take(p, enter))
                && let Some(stop) = self.vars.move_stop
            {
                self.instance.send(stop);
            }
            if let Some((enter, _)) = self.pose_events() {
                // Already on the marker: into the pose at once.
                let instant = (first || moved.length() < INSTANT_REACH)
                    .then(|| self.instant_event())
                    .flatten();
                let enter = enter.to_owned();
                match instant.and_then(|e| self.project.event(&e)) {
                    Some(id) => {
                        self.instance.send(id);
                        self.rooted = None;
                        self.instant = Some((id, enter, (feet, yaw)));
                    }
                    None => self.enter(&enter, (feet, yaw)),
                }
                self.exit = None;
            } else {
                self.instant = None;
            }
        }
        let project = Arc::clone(&self.project);
        let p = &*project;
        if self.pose.is_some() {
            self.posed_at = Some((feet, yaw));
        }
        // Seated, lying, or getting up: the graph is in its furniture
        // states, which take no locomotion events (a `moveStart` sent
        // then would be lost).
        let posed = self.pose.is_some_and(|(k, ..)| k != MarkerUse::Stand)
            || self.exit.is_some()
            || self.getting_up.is_some();
        if posed {
            self.moving = false;
            self.turning = 0;
            self.unsent = None;
            // Not sent while posed, but still owed only for their window.
            for (_, left) in &mut self.gait {
                *left -= dt;
            }
        }

        if self.leaving_saddle > 0.0 {
            self.leaving_saddle -= dt;
            self.instance.send_named(p, "HorseExitOut");
        }
        let seating = std::mem::take(&mut self.seating);
        let speed = if posed || seating { 0.0 } else { speed };
        if let Some(f) = self.flight {
            self.feed_flight(f);
        } else {
            for v in self.vars.speed.into_iter().flatten() {
                self.instance.set(v, speed);
            }
        }
        if !posed && self.flight.is_none() {
            if !self.moving && speed > START_SPEED {
                self.moving = true;
                if self.turning != 0 {
                    self.instance.send_named(p, "turnStop");
                    self.turning = 0;
                }
                self.unsent = self.vars.move_start;
                self.running = speed > RUN_SPEED;
                self.gait.clear();
                self.owe(self.vars.sprint_stop);
                self.owe_pace();
            } else if self.moving && speed < STOP_SPEED {
                self.moving = false;
                self.gait.clear();
                self.unsent = self.vars.move_stop;
            } else if self.moving && (speed > RUN_SPEED) != self.running {
                self.running = !self.running;
                self.owe_pace();
            }
            for (e, left) in &mut self.gait {
                self.instance.send(*e);
                *left -= dt;
            }
            // Until a state takes it: one sent while the graph fades from
            // other states (getting up, say) into its locomotion machine
            // finds no state that takes it yet.
            if let Some(e) = self.unsent {
                self.instance.send(e);
            }
        }
        // What the machines that start moving or standing go by (the legs
        // under a guard, an equip, a cast, a stagger). TODO(unverified):
        // that the engine writes it so; the graphs read it and none sets it.
        if let Some(v) = self.vars.sync_moving {
            self.instance.set(v, f32::from(u8::from(self.moving)));
        }
        if self.moving && self.flight.is_none() && moved.truncate().length_squared() > 1e-6 {
            let heading = moved.y.atan2(moved.x);
            // Clockwise from the facing, in turns.
            let direction = (wrap_pi(yaw - heading) / std::f32::consts::TAU).rem_euclid(1.0);
            if let Some(v) = self.vars.direction {
                self.instance.set(v, direction);
            }
            if let Some(v) = self.vars.direction_forward {
                let forward = !(0.25..=0.75).contains(&direction);
                self.instance.set(v, if forward { 1.0 } else { 0.0 });
            }
        }

        // Turning in place.
        let rate = if dt > 0.0 { turned / dt } else { 0.0 };
        if !self.moving && !posed && self.flight.is_none() {
            let want = if rate > TURN_RATE {
                1
            } else if rate < -TURN_RATE {
                -1
            } else {
                0
            };
            if let Some(v) = self.vars.turn_delta {
                self.instance.set(v, rate.to_degrees().clamp(-180.0, 180.0));
            }
            if want != self.turning {
                let event = match want {
                    1 => "turnLeft",
                    -1 => "turnRight",
                    _ => "turnStop",
                };
                self.instance.send_named(p, event);
                self.turning = want;
                // A turn under way: no longer owed the first `turnStop`.
                let stop = self.vars.turn_stop;
                self.gait.retain(|(e, _)| Some(*e) != stop);
            }
        }
        // The tree gives a coffin and an altar the bed's quick exit, which
        // their states do not take: out by the plain one then.
        if let Some(x) = &mut self.exit
            && let (Some(quick), Some(plain)) = (x.unsent, x.plain)
        {
            let takes = |e: u16| {
                let name = p.events.get(usize::from(e));
                name.is_some_and(|n| self.instance.would_take(p, n))
            };
            if !takes(quick) && takes(plain) {
                x.unsent = Some(plain);
                x.plain = None;
                x.quick = false;
            }
        }
        if let Some(e) = self.exit.and_then(|e| e.unsent) {
            self.instance.send(e);
        }
        // The get-up event follows the ragdoll event by an update.
        if let Some(g) = &mut self.getting_up {
            match g.sent {
                0 => g.sent = 1,
                1 => {
                    self.instance.send_named(p, GET_UP_START);
                    g.sent = 2;
                }
                _ => {}
            }
        }
        // `SneakStart` each update: a state machine entered since that
        // does not start by `iIsInSneak` ([`sky_hkx::graph::SNEAK_SYNC`])
        // starts standing, and a graph already sneaking takes it no
        // further.
        let (sneaking, told) = self.sneaking;
        if sneaking != told {
            self.set_variable("iIsInSneak", f32::from(u8::from(sneaking)));
        }
        if sneaking && !posed {
            self.instance.send_named(p, "SneakStart");
        } else if !sneaking && told {
            self.instance.send_named(p, "SneakStop");
        }
        self.sneaking.1 = sneaking;
        self.instance.update(p, dt);
        self.keep_cart_offset();
        for &e in self.instance.raised() {
            if let Some(name) = p.events.get(usize::from(e)) {
                self.nocked = nocked_after(self.nocked, name);
            }
        }
        crate::combat::shout::after_update(self);
        // Up from furniture, whose exit may say nothing of what it held;
        // first, as an unload goes before what is asked for next.
        if self.stood_up() {
            self.held.clear();
        }
        let events = &self.project.events;
        let name = |e: u16| events.get(usize::from(e)).map(String::as_str);
        let texts = self.instance.payloads().iter();
        self.held.follow(
            self.instance.raised().iter().filter_map(|&e| name(e)),
            texts.filter_map(|(e, t)| Some((name(*e)?, t.as_str()))),
        );
        if let Some(e) = self.attack_sent.take() {
            let taken = self.instance.taken().contains(&e);
            self.attack_taken = Some(taken);
            // A refused attack moves nobody, and leaves one under way be.
            if taken {
                let bash = p
                    .events
                    .get(usize::from(e))
                    .is_some_and(|n| n.to_ascii_lowercase().starts_with("bash"));
                self.lunge = Some(Lunge {
                    elapsed: 0.0,
                    before: self.playing.clone(),
                    bash,
                });
                self.follower.reset();
            }
        }
        if let Some(g) = &mut self.getting_up {
            g.elapsed += dt;
            let done = p
                .event(GET_UP_DONE)
                .is_some_and(|e| self.instance.raised().contains(&e));
            if (done && g.sent == 2) || g.elapsed > GET_UP_TIMEOUT {
                self.getting_up = None;
            }
        }
        if let Some((id, enter, anchor)) = self.instant.take()
            && !self.instance.taken().contains(&id)
        {
            // No state takes it (the vanilla human graph has the
            // `...EnterInstant` events, but none of its states takes them
            // from standing): the enter clip instead.
            self.enter(&enter, anchor);
        }
        if let Some(e) = self.owed_enter {
            if self.instance.taken().contains(&e) {
                self.owed_enter = None;
            } else if let Some(r) = &mut self.rooted {
                // Its clip has not started: looked for from when it does.
                r.elapsed = 0.0;
            }
        }
        if self
            .unsent
            .is_some_and(|e| self.instance.taken().contains(&e))
        {
            self.unsent = None;
        }
        let taken = self.instance.taken();
        self.gait
            .retain(|(e, left)| *left > 0.0 && !taken.contains(e));
        if self.insists && self.exit.is_some_and(|e| e.unsent.is_some()) && self.standing() {
            // Its enter clip played and returned to standing by itself (a
            // one-shot furniture idle): nothing takes the exit event.
            self.exit = None;
            self.rooted = None;
        }
        // Standing, or with the weapon out, with no word of being up:
        // something else took the graph out of the furniture states (an
        // equip, a stagger), and none will come.
        let left = self.exit.is_some() && (self.standing() || self.raised_up());
        let up = self.exit.is_some() && self.stood_up();
        if let Some(e) = &mut self.exit {
            if e.unsent.is_some_and(|x| self.instance.taken().contains(&x)) {
                e.unsent = None;
            }
            if e.done {
                // The exit-done event was delivered in this update: the
                // graph is back in its locomotion states, where the exit
                // clip left it.
                let quick = e.quick;
                self.exit = None;
                self.settle = Some(0.0);
                if let Some(mut r) = self.rooted.take()
                    && r.kind == Rooting::Exit
                    && r.clip.is_some()
                {
                    // Up before the clip is over (the quick exit), the
                    // actor would stand inside its seat: it goes on, soon,
                    // to where the clip ends.
                    let end = r.clip.and_then(|a| p.motion(a)).map(root_motion::total);
                    let end = end.filter(|all| {
                        quick
                            && all.at.is_finite()
                            && all.turn.is_finite()
                            && all.at.length() <= MAX_ROOT_OFFSET
                    });
                    let at = r.offset.place(r.anchor.0, r.anchor.1);
                    if let Some(end) = end {
                        r.glide = Some((end.relative_to(r.offset), 0.0));
                        (r.anchor, r.offset) = (at, Offset::ZERO);
                        self.rooted = Some(r);
                    } else {
                        self.landing = Some(at);
                        self.last = Some(at);
                    }
                }
            } else if e.elapsed > EXIT_TIMEOUT || e.asked > EXIT_TIMEOUT * 2.0 {
                // The graph never got up: start it over, standing.
                self.restart();
            } else {
                e.asked += dt;
                if e.unsent.is_none() {
                    e.elapsed += dt;
                }
                let done = self.vars.exit_done;
                e.done = up || done.is_some_and(|d| self.instance.raised().contains(&d));
                if !e.done && left && e.asked > EXIT_UNHEARD {
                    self.exit = None;
                    self.rooted = None;
                }
            }
        }
        if let Some(t) = &mut self.settle {
            *t += dt;
            if !self.instance.fading() || *t > SETTLE_TIMEOUT {
                self.settle = None;
            }
        }
        self.follow_root(dt);
        self.follow_lunge(dt);
        self.follow_pace(dt, posed);
        self.follow_pair();
        self.playing.clear();
        self.playing
            .extend(self.instance.clips().iter().map(|c| c.animation));
    }

    /// Whether the graph just raised [`GRAPH_UP`] in a standing state. A
    /// state left while the furniture is still in use raises it too (the
    /// woodchopper's picking up, a carried bucket), and then none is.
    pub fn stood_up(&self) -> bool {
        let raised = self.instance.raised();
        self.vars.graph_up.is_some_and(|e| raised.contains(&e))
            && self.states().iter().any(|s| s == STANDING_STATE)
    }

    /// Whether the graph is putting its weapon away: its states take no
    /// enter event of furniture until the clip is over.
    pub fn sheathing(&self) -> bool {
        self.states().iter().any(|s| s == "Weap_Unequip_State")
    }

    /// Whether the graph is in the states of a drawn weapon or raised
    /// hands, done fading to them.
    fn raised_up(&self) -> bool {
        !self.instance.fading() && self.hands_up().is_some()
    }

    /// Whether the graph is in its standing states, done fading to them.
    fn standing(&self) -> bool {
        !self.instance.fading() && self.states().iter().any(|s| s == STANDING_STATE)
    }

    /// Writes how the actor flies into the graph's variables.
    fn feed_flight(&mut self, f: FlightFeed) {
        for v in self.vars.speed.into_iter().flatten() {
            self.instance.set(v, f.speed.max(0.0));
        }
        let set = |i: &mut Instance, v: Option<u16>, x: f32| {
            if let Some(v) = v {
                i.set(v, x);
            }
        };
        // Straight ahead, as flying actors face where they go.
        set(&mut self.instance, self.vars.direction, 0.0);
        set(
            &mut self.instance,
            self.vars.turn_delta,
            f.turn.to_degrees().clamp(-180.0, 180.0),
        );
        set(&mut self.instance, self.vars.pitch, f.pitch.to_degrees());
        set(&mut self.instance, self.vars.pitch_delta, 0.0);
        // Up is positive, from -1 to 1 of the speed.
        let up = if f.speed.abs() > 1.0 {
            (f.climb / f.speed).clamp(-1.0, 1.0)
        } else {
            0.0
        };
        set(&mut self.instance, self.vars.move_dir_z, up);
    }

    /// Places the actor by the root motion of its enter or exit clip
    /// (see the module docs).
    fn follow_root(&mut self, dt: f32) {
        let Some(mut r) = self.rooted else {
            return;
        };
        let p = &*self.project;
        r.elapsed += dt;
        if let Some((rest, gone)) = r.glide {
            let gone = gone + dt;
            let part = (gone / GLIDE).min(1.0);
            r.offset = Offset {
                at: rest.at * part,
                turn: rest.turn * part,
            };
            r.glide = Some((rest, gone));
            if part < 1.0 {
                self.rooted = Some(r);
            } else {
                let at = r.offset.place(r.anchor.0, r.anchor.1);
                self.landing = Some(at);
                self.last = Some(at);
                self.rooted = None;
            }
            return;
        }
        if r.clip.is_none() && r.elapsed <= ROOT_FIND + dt {
            // The heaviest clip that started since and moves the root.
            r.clip = self
                .instance
                .clips()
                .iter()
                .filter(|c| !self.playing.contains(&c.animation))
                .find(|c| p.motion(c.animation).is_some_and(root_motion::moves))
                .map(|c| c.animation);
        }
        let now = r
            .clip
            .and_then(|a| self.instance.clips().iter().find(|c| c.animation == a));
        match (r.clip.and_then(|a| p.motion(a)), now) {
            (Some(m), Some(c)) if !r.over => {
                let at = root_motion::sample(m, c.time);
                let offset = match r.kind {
                    Rooting::Enter => at.relative_to(root_motion::total(m)),
                    Rooting::Exit => at,
                };
                // The data file may say anything: a placement that is
                // not one is left out.
                r.offset = if offset.at.is_finite()
                    && offset.turn.is_finite()
                    && offset.at.length() <= MAX_ROOT_OFFSET
                {
                    offset
                } else {
                    Offset::ZERO
                };
                if r.kind == Rooting::Enter && r.elapsed > ENTER_TIMEOUT {
                    r.over = true;
                }
            }
            // The clip is over: an enter is on the marker; an exit keeps
            // where it ended.
            (Some(_), _) => r.over = true,
            // No clip moves the root: in place.
            (None, _) if r.elapsed > ROOT_FIND => r.over = true,
            (None, _) => {}
        }
        self.rooted = match r.kind {
            Rooting::Enter if r.over => None,
            _ => Some(r),
        };
    }

    /// Tells the graph the actor's body build, `weight` 0..=1 (the NPC's
    /// weight over 100): the graph's expressions turn it into the weights
    /// of the additive body clips: `mt_idle_skinny` from full at 0 to
    /// none at 1, `mt_idlemuscularoffset` the other way (see
    /// [`BODY_WEIGHT_VARIABLE`]; unverified against the engine).
    pub fn set_body_weight(&mut self, weight: f32) {
        let weight = if weight.is_finite() {
            weight.clamp(0.0, 1.0)
        } else {
            DEFAULT_BODY_WEIGHT
        };
        self.body_weight = weight;
        let p = &*self.project;
        self.instance
            .set_named(p, BODY_WEIGHT_VARIABLE, weight * 0.5);
    }

    /// The body build the graph is told.
    pub fn body_weight(&self) -> f32 {
        self.body_weight
    }

    /// The attack clips play at the weapon's speed, which the game sets
    /// (`weaponSpeedMult`, `leftWeaponSpeedMult`: 1 for a weapon of speed
    /// 1; some graphs start the left one at 0). TODO(unverified): the
    /// weapon record's speed is not read.
    fn set_weapon_speeds(&mut self) {
        let p = &*self.project;
        for name in ["weaponSpeedMult", "leftWeaponSpeedMult"] {
            self.instance.set_named(p, name, 1.0);
        }
    }

    /// How fast the root of the clips the graph plays moves the actor
    /// over the ground ([`Animator::pace`]): how far each clip's root went over
    /// this update (the graph plays its clips faster or slower than they
    /// were authored), weighted by the clip's weight on the root bone; a
    /// clip that has only just started goes at its authored speed.
    fn follow_pace(&mut self, dt: f32, posed: bool) {
        self.pace = None;
        std::mem::swap(&mut self.pace_last, &mut self.pace_times);
        self.pace_times.clear();
        self.pace_times
            .extend(self.instance.clips().iter().map(|c| (c.animation, c.time)));
        let drives = self.moving
            && !posed
            && self.rooted.is_none()
            && self.lunge.is_none()
            && self.exit.is_none()
            && self.getting_up.is_none();
        if !drives {
            self.pace_still = 0.0;
            return;
        }
        let p = &*self.project;
        // The roots' motion over the ground: a step back or to the side
        // counts as one ahead does.
        let (mut all, mut known, mut sum) = (0.0f32, 0.0f32, glam::Vec2::ZERO);
        for c in self.instance.clips() {
            let w = c.weight * root_motion::share(on_root_bone(p, c));
            all += w;
            if let Some(m) = p.motion(c.animation) {
                known += w;
                let before = self.pace_last.iter().find(|(a, _)| *a == c.animation);
                sum += w * match before {
                    Some(&(_, t)) if dt > 1e-4 => {
                        root_motion::travelled(m, t, c.time).at.truncate() / dt
                    }
                    _ => root_motion::velocity(m, c.time).truncate(),
                };
            }
        }
        // Clips without motion data say nothing: the pace is what the
        // others give, if they are most of the pose.
        if all <= 0.0 || known < all * 0.5 {
            self.pace_still = 0.0;
            return;
        }
        let pace = (sum / known).length();
        if pace < MIN_PACE {
            self.pace_still += dt;
        } else {
            self.pace_still = 0.0;
        }
        if self.pace_still <= PACE_GRACE {
            self.pace = Some(pace);
        }
    }

    /// How fast the clips the graph plays move the actor over the ground
    /// (units per second): while it walks, the AI moves it at this
    /// pace in place of its gait's speed, so that its feet do not slide
    /// (see the module docs). `None` when it does not walk, when the
    /// pose has no root motion data, or when its clips have not moved it
    /// for [`PACE_GRACE`] seconds.
    pub fn pace(&self) -> Option<f32> {
        self.pace
    }

    /// Adds up the root motion of the clips of an attack under way. A clip
    /// whose speed follows the actor's own ([`ClipSample::paced`]) adds
    /// none: the actor's input moves it already.
    fn follow_lunge(&mut self, dt: f32) {
        let Some(lunge) = &mut self.lunge else {
            return;
        };
        lunge.elapsed += dt;
        let p = &*self.project;
        let (elapsed, bash) = (lunge.elapsed, lunge.bash);
        // A stagger cuts the attack short with no `attackStop`: what
        // starts after it is not the attack's to move by.
        let taken = self.instance.taken();
        if p.event("staggerStart").is_some_and(|e| taken.contains(&e)) {
            self.lunge = None;
            return;
        }
        // An additive clip's weight is no share of the pose.
        let clips: Vec<ClipSample> = root_motion::on_root(self.instance.clips(), |c| {
            if p.is_additive(c.animation) {
                0.0
            } else {
                on_root_bone(p, c)
            }
        })
        .into_iter()
        .filter(|c| !c.paced && !lunge.before.contains(&c.animation))
        .collect();
        let step = self.follower.step(&clips, |a| p.motion(a));
        if self.rooted.is_none() && self.pose.is_none() {
            self.root_step = self.root_step.then(step);
        }
        let stop = if bash { "bashStop" } else { "attackStop" };
        if elapsed > LUNGE_TIMEOUT || self.raised(stop) {
            self.lunge = None;
        }
    }

    /// The graph back in its start states (standing), keeping the
    /// variables the game sets.
    fn restart(&mut self) {
        let first_person = self.variable("i1stPerson").unwrap_or(0.0);
        let p = &*self.project;
        self.held.clear();
        let mut fresh = Instance::new(p);
        fresh.set_named(p, "i1stPerson", first_person);
        fresh.set_named(p, BODY_WEIGHT_VARIABLE, self.body_weight * 0.5);
        fresh.update(p, 0.0);
        self.instance = fresh;
        // The fresh graph has not heard of the sneak.
        self.sneaking.1 = false;
        self.set_weapon_speeds();
        self.pace = None;
        self.pace_still = 0.0;
        self.pace_times.clear();
        self.pace_last.clear();
        self.exit = None;
        self.settle = None;
        self.getting_up = None;
        self.rooted = None;
        self.lunge = None;
        self.attack_sent = None;
        self.moving = false;
        self.turning = 0;
        self.unsent = None;
        self.owed_enter = None;
        self.gait.clear();
        self.owe(self.vars.turn_stop);
    }

    /// Sends the enter event `enter` of a pose taken at `anchor`, its
    /// clip placed by root motion.
    fn enter(&mut self, enter: &str, anchor: (Vec3, f32)) {
        self.instance.send_named(&self.project, enter);
        if self.insists {
            self.owed_enter = self.project.event(enter);
        }
        self.rooted = Some(Rooted {
            kind: Rooting::Enter,
            anchor,
            clip: None,
            offset: Offset::ZERO,
            elapsed: 0.0,
            over: false,
            told: false,
            glide: None,
        });
    }

    /// Sends `event` until a state takes it, for [`GAIT_WINDOW`].
    fn owe(&mut self, event: Option<u16>) {
        if let Some(e) = event {
            self.gait.retain(|(x, _)| *x != e);
            self.gait.push((e, GAIT_WINDOW));
        }
    }

    /// The walk or run event for the actor's gait, in place of the other.
    fn owe_pace(&mut self) {
        let (now, other) = if self.running {
            (self.vars.run_start, self.vars.walk_start)
        } else {
            (self.vars.walk_start, self.vars.run_start)
        };
        self.gait.retain(|(x, _)| Some(*x) != other);
        self.owe(now);
    }

    /// The animation that holds the actor in its furniture pose (a seat or
    /// a bed), when it is a new one since the last call: the actor is not
    /// getting on or off, and one clip plays almost alone. The AI measures
    /// it to put the root where the clip puts the body on the marker
    /// ([`sky_ai::furniture::FurnitureSet::hold_height`]).
    pub fn new_hold_clip(&mut self) -> Option<u32> {
        if !self
            .pose
            .is_some_and(|(k, ..)| matches!(k, MarkerUse::Sit | MarkerUse::Sleep))
            || self.busy()
            || self.owed_enter.is_some()
        {
            return None;
        }
        let first = self.instance.clips().first()?.animation;
        let weight: f32 = self
            .instance
            .clips()
            .iter()
            .filter(|c| c.animation == first)
            .map(|c| c.weight)
            .sum();
        if weight < HOLD_WEIGHT || self.told_clip == Some(first) {
            return None;
        }
        self.told_clip = Some(first);
        Some(first)
    }

    /// The clip that moves the actor into its seat or bed, once, when it
    /// starts to play. It ends in the pose, so its last frame says where
    /// the root goes ([`Animator::set_root_height`]) before the clip that
    /// holds the pose plays ([`Animator::new_hold_clip`]).
    pub fn new_enter_clip(&mut self) -> Option<u32> {
        if !self
            .pose
            .is_some_and(|(k, ..)| matches!(k, MarkerUse::Sit | MarkerUse::Sleep))
        {
            return None;
        }
        let r = self.rooted.as_mut()?;
        if r.kind != Rooting::Enter || r.told {
            return None;
        }
        r.told = r.clip.is_some();
        r.clip
    }

    /// The marker's root is at height `z` after all: what an enter or
    /// exit under way is drawn from.
    pub fn set_root_height(&mut self, z: f32) {
        if let Some(r) = self.rooted.as_mut().filter(|_| z.is_finite()) {
            r.anchor.0.z = z;
        }
    }

    /// The clips the graph plays, heaviest first.
    pub fn clips(&self) -> &[ClipSample] {
        self.instance.clips()
    }

    /// The clips for the renderer.
    pub fn mix(&self) -> ClipMix {
        ClipMix::new(self.clips()).with_nocked(self.nocked)
    }

    /// The `iState` the graph is in ([`Instance::state`]).
    pub fn state(&self) -> i32 {
        self.instance.state()
    }

    /// The graph's active states (for diagnostics).
    pub fn states(&self) -> Vec<String> {
        self.instance.active_states(&self.project)
    }
}

/// Whether an arrow is on the bow after the graph raised `event`: the
/// draw clips attach it, the release clip and the states that put weapons
/// away or take them out let it go (the annotations and notify events of
/// the game's behavior files).
fn nocked_after(nocked: bool, event: &str) -> bool {
    if event.eq_ignore_ascii_case("arrowAttach") {
        true
    } else if event.eq_ignore_ascii_case("arrowRelease")
        || event.eq_ignore_ascii_case("arrowDetach")
    {
        false
    } else {
        nocked
    }
}

/// `a` wrapped into `-π..=π`.
fn wrap_pi(a: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    let a = (a + PI).rem_euclid(TAU) - PI;
    if a < -PI { a + TAU } else { a }
}

#[cfg(test)]
#[path = "animation_tests.rs"]
mod tests;
