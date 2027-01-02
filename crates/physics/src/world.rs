//! The collision world: the bodies of placed models and landscape,
//! mirrored from what the scene shows, plus the fixed-step clock.
//!
//! The world follows the scene: [`CollisionWorld::add_instance`] and
//! [`CollisionWorld::retain_instances`] take the same calls as the
//! renderer's scene, so references that scripts enable, disable or move
//! gain, lose or move their collision too. Shapes are built on the
//! loader's workers; [`CollisionWorld::update`] inserts the ready ones
//! (instances and landscape alike) within a time budget, so neither a load
//! nor a large cell blocks the frame.
//!
//! # Keys
//!
//! An instance a caller can name (a reference) is added with
//! [`CollisionWorld::add_reference`] under a key of its choosing; every
//! later call about it (a door opening, a body's pose, a trigger event)
//! uses that key. Instances added with [`CollisionWorld::add_instance`]
//! get keys with [`ANONYMOUS`] set.
//!
//! # What a model becomes
//!
//! By the parts of its collision ([`crate::layers::Layers::role`]): fixed
//! colliders; one simulated body (all its dynamic parts merged); one
//! sensor volume (its trigger parts).
//!
//! # Joints
//!
//! A model whose bodies have constraints (an unskinned one) gets one body
//! per `bhkRigidBody`, joined by rapier impulse joints; a constraint to a
//! fixed body or to the world holds to a fixed anchor at the instance's
//! pose. Parts of one instance never collide with each other. Each body
//! is drawn by its own id ([`draw_id`]) as its part of the model
//! ([`part_model`]); the fixed rest is handed out once, asleep, with the
//! id of [`REST_PART`]. A breakable joint goes once the force it holds
//! passes its threshold.
//!
//! # Clutter
//!
//! A simulated body is a rapier dynamic body with the mass, friction,
//! restitution, damping and gravity factor of its construction info; its
//! centre of mass and inertia come from the shape at uniform density
//! (a ragdoll's bodies take the authored inertia tensor instead).
//! Bodies are built from the instance's placed pose, so a placed item
//! starts where the plugin put it and settles from there.
//!
//! The cost is bounded two ways:
//!
//! - A body is inserted fixed, at its placed pose, like the engine's
//!   placed clutter. (Items placed inside other geometry, a broom a hand
//!   deep in a floor trim, would otherwise be thrown out of it, or through
//!   it, at load.) It becomes dynamic, and awake, only by one of:
//!   - [`CollisionWorld::push`], the character walking into it;
//!   - [`CollisionWorld::activate`] / [`CollisionWorld::activate_all`],
//!     the calls for anything else that moves a body, such as an arrow, a
//!     spell, the player picking it up or a script (none of them exist in
//!     the game yet);
//!   - touching an awake body: every step, a placed body that an awake
//!     one is about to touch (its shape swept along its velocity for the
//!     step, within [`WAKE_MARGIN`], however fast it goes; or resting on
//!     it within [`SUPPORT_REACH`]) wakes, so a pushed bowl pushes the
//!     apples it runs into, and the plate on it falls when it is pushed
//!     away. The wake is one hop per step, outward from the awake body,
//!     and passes through a pile only while something in it is awake. A
//!     pair deeper in one another than [`WAKE_DEPTH`] does not wake (that
//!     is how the plugin placed them, not a collision), and sensors and
//!     colliders that do not interact by layer never do.
//!
//!   Nothing else wakes a body: not the landscape or static instances
//!   (they never become dynamic), and not a nearby cell load.
//! - A body that falls more than [`FALL_LIMIT`] below where it was placed
//!   with no ground under it is put back there, fixed.
//! - Over [`MAX_ACTIVE_BODIES`] awake bodies, the slow ones farthest from
//!   the focus are put to sleep until the count is back under it. A body
//!   that moves is never frozen (it would hang in mid-air): the cap is
//!   soft, and the count falls as the bodies settle (the Mare's 228
//!   items all fall at load and are asleep after about 40 s).
//!
//! Bodies fall asleep by rapier's default rule once at rest (below its
//! velocity thresholds for half a second), after which they cost nothing
//! but memory. Their
//! poses go out through [`CollisionWorld::take_pose_updates`], with
//! interpolation between the last two steps.
//!
//! # Triggers
//!
//! The sensor volume of an instance reports occupants the caller senses
//! ([`CollisionWorld::sense`]): [`TriggerEvent`]s when one enters or
//! leaves. Sensors never block anything.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::{Mat4, Quat, Vec2, Vec3};
use rapier3d::geometry::BoundingVolume;
use rapier3d::math::{Pose, Rotation, Vector};
use rapier3d::parry::query::{ShapeCastOptions, cast_shapes, contact};
use rapier3d::prelude::{
    ActiveHooks, CoefficientCombineRule, Collider, ColliderBuilder, ColliderHandle, GenericJoint,
    GenericJointBuilder, Group, ImpulseJointHandle, InteractionGroups, JointAxesMask, JointAxis,
    MassProperties, PairFilterContext, PhysicsHooks, PhysicsWorld, QueryFilter, QueryFilterFlags,
    QueryPipeline, Ray, RigidBodyBuilder, RigidBodyHandle, RigidBodyType, SharedShape, SolverFlags,
    SpringCoefficients,
};

mod cart;
mod ragdoll;
mod saved;
mod strike;
mod traps;
pub use cart::{CartRig, CartWheel};
pub use ragdoll::{
    BoneAt, HEAD_NODE, PlacedBone, RagdollBone, capsule_chain, capsule_of_bound, head_key,
    placed_pose,
};
pub use saved::{BodyState, MAX_RESTORED, RESTORE_GRACE_STEPS, RagdollBodyState, RagdollState};
pub use strike::Struck;
pub use traps::TrapContact;

use crate::build::{BodyShape, JointShape, ModelShapes, Surface};
use crate::collision::JointKind;
use crate::hull::Hull;
use crate::layers::{LayerMask, Layers};
use crate::loader::{Done, Job, Loader, ModelKey, ModelSource};
use crate::units::{game_point, havok_point, to_game, to_havok};

/// The original's physics rate: Havok steps at 60 Hz (`fMaxTime` =
/// 0.0166 in `Skyrim.ini` `[HAVOK]`).
pub const STEP: f32 = 1.0 / 60.0;
/// Gravity in Havok units (m/s²). TODO(unverified): Havok's default
/// (9.8); the original's `bhkWorld` value is not publicly documented.
pub const GRAVITY: f32 = 9.8;
/// Steps run at most per frame; a slower frame drops the rest of its time
/// (the world slows down instead of spiralling).
pub const MAX_STEPS_PER_FRAME: u32 = 4;
/// Simulated bodies awake after a step at most, as far as slow bodies can
/// be put to sleep: the farthest from the focus sleep first, a body that
/// moves never does (so the count can pass it for a while). TODO(unverified):
/// a bound of this port, not the original's (which also deactivates
/// distant bodies, by rules not documented).
pub const MAX_ACTIVE_BODIES: usize = 128;
/// A body must have been slower than [`SETTLE_LINEAR`] and
/// [`SETTLE_ANGULAR`] this many steps in a row (a quarter second) before
/// the cap may put it to sleep: a body at the top of a throw is slow for an
/// instant only.
pub const CAP_SLOW_STEPS: u32 = 15;
/// A body that falls this far (game units; about 30 m) below its
/// placed pose, with nothing below it to land on (or no position at all),
/// went through the world: it goes back there, fixed. One with ground
/// below is on a long real fall (down a shaft) and left to land.
pub const FALL_LIMIT: f32 = 2048.0;
/// An awake body touching a placed one wakes it only when they overlap by
/// less than this (game units): deeper is how the plugin placed them
/// (see [`CollisionWorld::step`]), not a collision.
///
/// A container whose collision is one convex hull (`basket01.nif`, open
/// crates) holds its contents inside that hull: they overlap it by more
/// than this, so moving the container does not wake them through the
/// overlap. They stay as placed until the container has moved about this
/// far (and the overlap is shallow), or something else wakes them; then
/// the hull pushes them out instead of carrying them. (A hull has no
/// inside to hold anything.)
pub const WAKE_DEPTH: f32 = 7.0;
/// How close (game units) a placed body has to be to an awake one for it
/// to wake: in contact, or about to be within the step.
pub const WAKE_MARGIN: f32 = 1.5;
/// How far (game units) above an awake, moving body a placed one may float
/// and still wake when that body moves: what rests on a body is not
/// always placed touching it (plugins leave plates a few units above the
/// table). Farther than this it stays in the air, as placed.
/// TODO(unverified): a bound of this port.
pub const SUPPORT_REACH: f32 = 8.0;
/// How deep (game units) a moving leaf is in a character before it gives
/// way: less is what walking up to it leaves.
const LEAF_GIVES: f32 = 0.5;
/// The collision membership of an open door's leaf, or of one swinging
/// shut: only the player's own controller meets it.
const OPEN_LEAF: Group = Group::GROUP_32;
/// Steps after a leaf last moved in which it still gives way, for who is
/// put there as a cell or a save loads.
const LEAF_WATCH: u32 = 120;
/// How often (steps) a body slower than the settling speeds looks ahead
/// for placed bodies to wake ([`CollisionWorld::step`]).
const SLOW_WAKE_STEPS: u64 = 4;

/// References removed at once past which what rests on them is not woken
/// ([`CollisionWorld::remove_references`]): that is a cell unloading, not
/// a script or the player taking a few away.
pub const MAX_SUPPORT_WAKE: usize = 64;
/// Placed bodies [`CollisionWorld::activate_all`] wakes per step at most,
/// nearest the focus first: a whole room knocked loose at once would
/// otherwise cost its first steps all together. TODO(unverified): a
/// bound of this port.
pub const ACTIVATIONS_PER_STEP: usize = 16;
/// Awake bodies the settling bookkeeping after a step
/// ([`CollisionWorld::step`]) looks at; the rest wait for a later step.
/// Poses, the fall check and the cap are never skipped. A count and not a
/// time: by the clock, what came to rest where depended on how busy the
/// machine was. TODO(unverified): a bound of this port.
pub const AFTER_STEP_BODIES: usize = 1024;
/// Bits of a [`PoseUpdate::draw`] id (and of a body's `user_data`) that
/// number the part of a jointed instance; 0 for the instance's first body.
pub const PART_SHIFT: u32 = 56;
const PART_MASK: u64 = 0x7f << PART_SHIFT;
/// The part number of the fixed rest of a jointed instance (what no body
/// moves), drawn where the instance was placed.
pub const REST_PART: u64 = 0x7f;

/// Bits every reference made at play has set (its FormID's plugin index
/// is all ones, `sky_runtime::CREATED_PLUGIN`); they reach into the part
/// number's bits, where such a key has [`CREATED_HIGH`].
const CREATED_LOW: u64 = 0x00ff_ffff << 32;
const CREATED_HIGH: u64 = 0x3f << PART_SHIFT;

/// The id a part of the instance `key` is drawn by (`key` itself for
/// part 0).
pub fn draw_id(key: u64, part: u64) -> u64 {
    key ^ ((part & 0x7f) << PART_SHIFT)
}

/// The instance a draw id (or a collider's `user_data`) belongs to.
pub fn instance_of(id: u64) -> u64 {
    if id & CREATED_LOW == CREATED_LOW {
        (id & !PART_MASK) | CREATED_HIGH
    } else {
        id & !PART_MASK
    }
}

/// The part number of a draw id.
fn part_of(id: u64) -> u64 {
    ((id ^ instance_of(id)) & PART_MASK) >> PART_SHIFT
}

/// The model key a part of a jointed model is drawn with: the shapes of
/// `model` whose nearest ancestor among `nodes` (block indices of the
/// nodes bodies move) is `node`, or with no such ancestor for `None` (the
/// fixed rest). `model|node|n1,n2,...` (`-` for the rest), read back by
/// the renderer.
pub fn part_model(model: &str, node: Option<u32>, nodes: &[u32]) -> String {
    let list: Vec<String> = nodes.iter().map(u32::to_string).collect();
    match node {
        Some(n) => format!("{model}|{n}|{}", list.join(",")),
        None => format!("{model}|-|{}", list.join(",")),
    }
}
/// A body awake and staying in place ([`SETTLE_DISTANCE`], [`SETTLE_TURN`])
/// this long is put to sleep, even if rapier would keep it awake
/// (items piled on each other keep nudging one another forever, and one
/// restless body keeps its whole pile awake). TODO(unverified): a bound of
/// this port; Havok's deactivation rules are not documented.
pub const SETTLE_STEPS: u32 = 4 * 60;
/// A body slower than [`SETTLE_LINEAR`] and [`SETTLE_ANGULAR`] this long
/// (ten seconds) is put to sleep wherever it goes: a slide slower than that
/// for so long is a creep that never ends (a goblet rocking along a table).
/// Shorter slow slides go on. TODO(unverified): a bound of this port.
pub const SLOW_SETTLE_STEPS: u32 = 10 * 60;
/// A body that stays within this distance (Havok metres) and
/// [`SETTLE_TURN`] of where it was for [`SETTLE_STEPS`] counts as settled
/// whatever its speed (resting contacts jitter).
pub const SETTLE_DISTANCE: f32 = 0.05;
/// See [`SETTLE_DISTANCE`] (radians). Not tighter: a cheese wheel rocking
/// on its rim wobbled by about 0.24 rad for as long as it was awake, which
/// the previous 0.1 never counted as settled, so it kept its whole pile
/// awake.
pub const SETTLE_TURN: f32 = 0.3;
/// A body not jointed that stays within this distance (Havok metres) of
/// one place for [`SLOW_SETTLE_STEPS`] counts as settled, however fast it
/// turns or shakes: a dropped dagger rocking among others never met the
/// tighter rules, and its whole heap stayed awake with it (rapier sleeps
/// touching bodies only together). TODO(unverified): a bound of this port.
pub const SETTLE_REACH: f32 = 0.3;
/// A body faster than this (Havok units per second) is not put to sleep by
/// [`SETTLE_REACH`]: it was struck or falls, and is going somewhere.
/// TODO(unverified): a bound of this port.
pub const SETTLE_REACH_SPEED: f32 = 1.0;
/// How far below a fallen body [`CollisionWorld::step`] looks for ground
/// (Havok metres).
const GROUND_SEARCH: f32 = 100_000.0;
/// Speed (Havok units per second) under which a body counts as settling.
pub const SETTLE_LINEAR: f32 = 0.3;
/// Angular speed (radians per second) under which a body counts as
/// settling.
pub const SETTLE_ANGULAR: f32 = 2.0;
/// A jointed body (a hanging sign) settles only when it has all but
/// stopped: slower than this (radians per second) for [`JOINT_SLOW_STEPS`],
/// or within [`JOINT_SETTLE_TURN`] of where it was for [`SETTLE_STEPS`].
/// The loose rules of free bodies froze a sign mid-swing, visibly tilted.
/// TODO(unverified): a bound of this port.
pub const JOINT_SETTLE_ANGULAR: f32 = 0.05;
/// See [`JOINT_SETTLE_ANGULAR`] (a second).
pub const JOINT_SLOW_STEPS: u32 = 60;
/// A jointed body slower than [`JOINT_CALM_ANGULAR`] (and
/// [`SETTLE_LINEAR`]) this long is damped by at least
/// [`JOINT_CALM_DAMPING`] until it moves fast again ([`SETTLE_ANGULAR`]): a
/// sign's authored damping is low, and its last small swing died out over
/// minutes. With it the last swing dies out in seconds, back at the
/// joint's rest, and the sign sleeps there; a larger swing decays at its
/// own pace. TODO(unverified): a bound of this port.
pub const JOINT_CALM_STEPS: u32 = 60;
/// See [`JOINT_CALM_STEPS`] (radians per second): a hanging sign's swing
/// peaks below this only once it is a few hundredths of a radian.
pub const JOINT_CALM_ANGULAR: f32 = 0.3;
/// See [`JOINT_CALM_STEPS`] (linear and angular damping).
pub const JOINT_CALM_DAMPING: f32 = 1.5;
/// See [`JOINT_SETTLE_ANGULAR`] (radians).
pub const JOINT_SETTLE_TURN: f32 = 0.02;
/// A jointed body still restless after this long (a minute) settles by the
/// rules of free bodies: contacts that jitter it forever (a chain lying on
/// a table) must not keep it, and what it touches, awake.
pub const JOINT_RESTLESS_STEPS: u32 = 60 * 60;
/// Instances and landscape cells inserted per [`CollisionWorld::update`]
/// even when the budget is spent, so that work always advances.
pub const MIN_INSERTS: usize = 4;
/// Keys of instances added without one have this bit set.
pub const ANONYMOUS: u64 = 1 << 63;
/// How far above the ground a body pushed through it is put back, game
/// units. A bound of this port.
const RECOVER_LIFT: f32 = 2.0;
/// Recent step times kept for [`WorldStats`].
const STEP_SAMPLES: usize = 600;
/// Models whose shapes are kept with no instance using them.
const SPARE_MODELS: usize = 4096;

/// Whether `key` belongs to an instance added without one.
pub fn is_anonymous(key: u64) -> bool {
    key & ANONYMOUS != 0
}

#[derive(Clone)]
enum ModelState {
    Pending,
    Ready(Arc<ModelShapes>),
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntryState {
    Waiting,
    Inserted,
    /// The model has no collision for the character (or failed to load).
    Empty,
}

struct Entry {
    key: u64,
    model: Arc<str>,
    xf: Mat4,
    mk: ModelKey,
    pose: Pose,
    scale: f32,
    /// Game units.
    position: Vec3,
    state: EntryState,
    /// Fixed colliders (the ones that can move last).
    handles: Vec<ColliderHandle>,
    /// The colliders that can move, each with the node block that carries it.
    keyed: Vec<(u32, ColliderHandle)>,
    /// The `keyed` colliders that strike ([`CollisionWorld::trap_contacts`]),
    /// each with where it stood before it was last placed.
    traps: Vec<(ColliderHandle, Pose)>,
    /// How far each node block has moved from rest, in model units
    /// ([`CollisionWorld::set_node_poses`]).
    poses: Vec<(u32, Mat4)>,
    sensor: Option<ColliderHandle>,
    /// The simulated bodies (part `i` is drawn by `draw_id(key, i)`).
    bodies: Vec<RigidBodyHandle>,
    /// The colliders of `bodies`.
    body_colliders: Vec<ColliderHandle>,
    /// Joints between the bodies, and the fixed body that holds the ones
    /// to the model's fixed frame.
    joints: Vec<ImpulseJointHandle>,
    anchor: Option<RigidBodyHandle>,
    /// The bodies are jointed: each is drawn as its part of the model,
    /// and the fixed rest (what no body moves) by this model key.
    rest: Option<Arc<str>>,
    /// Whether the fixed colliders and the sensor take part (a disabled
    /// reference's do not).
    enabled: bool,
    /// The `keyed` colliders that are a door's leaves.
    leaves: Vec<ColliderHandle>,
    /// What the host last said of this door
    /// ([`CollisionWorld::set_door`]).
    door: Door,
    /// To be let fall once inserted ([`CollisionWorld::release`]).
    release: bool,
    /// The model's moving bodies stand as fixed shapes
    /// ([`CollisionWorld::add_static_reference`]).
    still: bool,
    /// The placed bodies that rested on the instance this one replaced:
    /// they wake once this one is in the world (or turns out to have no
    /// collision), not while it is still loading.
    wake_on_insert: Vec<RigidBodyHandle>,
}

/// How a placed door stands ([`CollisionWorld::set_door`]).
#[derive(Debug, Clone, Copy, Default)]
struct Door {
    /// Open, or still swinging shut.
    passable: bool,
    /// Its leaves are at the pose the host gave.
    posed: bool,
    /// Steps left in which a leaf that just moved still gives way.
    watch: u32,
}

struct Terrain {
    origin: Vec2,
    pending: bool,
    shape: Option<SharedShape>,
    handle: Option<ColliderHandle>,
}

/// The lists of one [`CollisionWorld::after_step`].
#[derive(Default)]
struct AfterStepScratch {
    /// The awake bodies, in the order they are seen to.
    order: Vec<RigidBodyHandle>,
    /// (distance to the focus squared, handle, may sleep under the cap)
    active: Vec<(f32, RigidBodyHandle, bool)>,
    settled: Vec<RigidBodyHandle>,
    /// (handle, calmed, authored damping)
    damp: Vec<(RigidBodyHandle, bool, (f32, f32))>,
    fallen: Vec<(u64, RigidBodyHandle, Pose)>,
    /// (handle, centre of mass before and after the step) of guarded ones
    crossed: Vec<(RigidBodyHandle, Vector, Vector)>,
}

impl AfterStepScratch {
    fn clear(&mut self) {
        self.order.clear();
        self.active.clear();
        self.settled.clear();
        self.damp.clear();
        self.fallen.clear();
        self.crossed.clear();
    }
}

/// A simulated body's last two step poses, for interpolation.
struct DynBody {
    handle: RigidBodyHandle,
    /// The instance's key.
    key: u64,
    /// What it is drawn as: the instance's model, or one part of a
    /// jointed one ([`part_model`]).
    drawn_model: Arc<str>,
    prev: Pose,
    curr: Pose,
    scale: f32,
    model: Arc<str>,
    /// Where the instance was placed.
    placed: Pose,
    /// The transform the instance was added with.
    original: Mat4,
    /// Whether the body was reported through [`CollisionWorld::take_promoted`]
    /// (when it became dynamic): until then the instance is drawn as placed.
    announced: bool,
    /// Steps in a row the body has been awake and slow.
    slow_steps: u32,
    /// Where the body was when it last moved more than
    /// [`SETTLE_DISTANCE`] or turned more than [`SETTLE_TURN`].
    anchor: Pose,
    /// Steps in a row the body has stayed near `anchor` (a body that
    /// jitters in place is fast every other step but goes nowhere).
    still_steps: u32,
    /// The place the body has stayed within [`SETTLE_REACH`] of, and for
    /// how many awake steps.
    place: Vector,
    place_steps: u32,
    /// Let fall by [`CollisionWorld::release`]: kept from sinking through
    /// what never moves.
    guarded: bool,
    /// Part of a jointed instance (settled by [`JOINT_SETTLE_ANGULAR`]).
    jointed: bool,
    /// Steps in a row a jointed body has been slower than
    /// [`JOINT_SETTLE_ANGULAR`].
    joint_slow_steps: u32,
    /// Steps in a row a jointed body has been slower than
    /// [`JOINT_CALM_ANGULAR`].
    calm_steps: u32,
    /// The authored (linear, angular) damping, and whether
    /// [`JOINT_CALM_DAMPING`] is in force instead.
    damping: (f32, f32),
    calmed: bool,
    /// The step the body last woke at, and the last step it was seen
    /// awake at.
    woke: u64,
    seen: u64,
}

impl DynBody {
    /// Steps in a row the body has been at rest, by speed or by place.
    fn resting(&self) -> u32 {
        self.slow_steps.max(self.still_steps)
    }

    /// Forgets how long the body has been at rest: something struck or
    /// woke it, and the settling rules must not put it straight back to
    /// sleep, which takes its velocity away.
    fn stir(&mut self) {
        self.anchor = self.curr;
        self.place = self.curr.translation;
        (self.slow_steps, self.still_steps, self.place_steps) = (0, 0, 0);
    }
}

/// Counts and timings of a [`CollisionWorld`].
#[derive(Debug, Clone, Default)]
pub struct WorldStats {
    /// Placed instances mirrored from the scene.
    pub instances: usize,
    /// Instances whose shapes are still being built.
    pub waiting: usize,
    pub colliders: usize,
    pub terrain_cells: usize,
    pub models_ready: usize,
    pub models_pending: usize,
    pub model_failures: usize,
    pub triangles: usize,
    /// Simulated bodies in the world.
    pub bodies: usize,
    /// Of those, awake after the last step.
    pub active_bodies: usize,
    /// Most awake after any step.
    pub peak_active_bodies: usize,
    /// Trigger volumes.
    pub sensors: usize,
    /// Character capsules ([`CollisionWorld::set_actor`]).
    pub actors: usize,
    pub steps: u64,
    /// Step time percentiles over the recent steps.
    pub step_p50: Duration,
    pub step_p99: Duration,
    pub step_max: Duration,
    /// Worker time per model build, total.
    pub build_time: Duration,
}

/// What a ray hit: the landscape cell with this key, or a placed instance.
#[derive(Debug, Clone, PartialEq)]
pub enum HitSurface {
    Terrain(u64),
    Instance { key: u64, model: Arc<str> },
}

/// The first surface under a point: its height (game units) and its owner.
#[derive(Debug, Clone, PartialEq)]
pub struct GroundHit {
    pub z: f32,
    pub surface: HitSurface,
    /// The Havok material of the triangle or primitive hit
    /// (`SkyrimHavokMaterial`, the CRC32 of the lowercase material name);
    /// `None` on the landscape, a simulated body, or a piece whose
    /// material is not known.
    pub material: Option<u32>,
}

/// What [`CollisionWorld::fixed_hit`] met.
#[derive(Debug, Clone, PartialEq)]
pub struct FixedHit {
    /// How far along the ray, in game units.
    pub distance: f32,
    /// The collision's normal there.
    pub normal: Vec3,
    /// The placed instance hit, by its model and placement; `None` on the
    /// landscape.
    pub instance: Option<(Arc<str>, Mat4)>,
}

/// Fixed-step accumulator: how many [`STEP`]s a frame of `dt` runs and
/// how far between the last two states to draw.
#[derive(Debug, Clone, Copy, Default)]
pub struct FixedStep {
    acc: f32,
}

impl FixedStep {
    /// Adds a frame of `dt` seconds; returns the steps to run now.
    pub fn advance(&mut self, dt: f32) -> u32 {
        self.acc += dt.max(0.0);
        let mut n = 0;
        while self.acc >= STEP && n < MAX_STEPS_PER_FRAME {
            self.acc -= STEP;
            n += 1;
        }
        if n == MAX_STEPS_PER_FRAME {
            self.acc = self.acc.min(STEP);
        }
        n
    }

    /// Interpolation factor between the previous and the current step.
    pub fn alpha(&self) -> f32 {
        (self.acc / STEP).clamp(0.0, 1.0)
    }
}

/// Where a simulated body is, to draw and to tell the game.
#[derive(Debug, Clone, PartialEq)]
pub struct PoseUpdate {
    /// The instance's key.
    pub key: u64,
    /// What to draw it by: `key` for a body that moves the whole model
    /// (and for the first body of a jointed one, which stands for the
    /// instance), [`draw_id`] for the other parts.
    pub draw: u64,
    /// The model to draw: the instance's, or one part of a jointed one
    /// ([`part_model`]).
    pub model: Arc<str>,
    /// Model to world (scale included) between the last two steps, to
    /// draw.
    pub transform: Mat4,
    /// The body's position after the last step (game units).
    pub position: Vec3,
    /// The body's orientation after the last step.
    pub rotation: Quat,
    /// The body is at rest: this is its last update until it moves again.
    pub asleep: bool,
}

/// A model instance that has become a simulated body: whatever draws it
/// from the instance list should stop, and draw the body's poses.
#[derive(Debug, Clone, PartialEq)]
pub struct Promoted {
    pub key: u64,
    pub model: Arc<str>,
    /// The transform the instance was added with.
    pub original: Mat4,
}

/// An occupant entering or leaving a trigger volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TriggerEvent {
    /// The key of the instance with the trigger volume.
    pub trigger: u64,
    /// The occupant, as the caller named it in [`CollisionWorld::sense`].
    pub occupant: u64,
    pub entered: bool,
}

/// See the module docs.
pub struct CollisionWorld {
    /// The water planes shown, by their scene key: the south-west and
    /// north-east corners and the surface's height.
    water: HashMap<u64, (Vec2, Vec2, f32)>,
    physics: PhysicsWorld,
    loader: Loader,
    models: HashMap<ModelKey, ModelState>,
    entries: Vec<Entry>,
    by_key: HashMap<u64, usize>,
    next_anonymous: u64,
    /// The doors to look at again each step ([`CollisionWorld::set_door`]).
    doors_watched: Vec<u64>,
    /// Models a staged space will need; their shapes are kept.
    prefetched: HashSet<ModelKey>,
    terrain: HashMap<u64, Terrain>,
    /// Landscape cells built and waiting to be inserted, oldest first.
    terrain_ready: VecDeque<u64>,
    /// Instances to insert, oldest first (indices go stale on removal and
    /// are re-checked).
    ready_queue: VecDeque<usize>,
    step_times: VecDeque<Duration>,
    steps: u64,
    build_time: Duration,
    failures: Vec<(String, String)>,
    triangles: usize,
    /// Where the player is (game units): bodies wake near it.
    focus: Vec3,
    max_active: usize,
    /// Insert in the order things were added, waiting for slow builds
    /// ([`CollisionWorld::settle`]: headless runs must be repeatable).
    strict_order: bool,
    bodies: HashMap<u64, DynBody>,
    /// Bodies whose pose to hand out (awake, or asleep since the last
    /// hand-out).
    dirty: HashSet<u64>,
    promoted: Vec<Promoted>,
    active_now: usize,
    peak_active: usize,
    events: Vec<TriggerEvent>,
    /// Occupant to the triggers it is inside.
    inside: HashMap<u64, HashSet<u64>>,
    /// Character capsules by key.
    actors: HashMap<u64, ActorCapsule>,
    /// Placed bodies [`CollisionWorld::activate_all`] still has to wake,
    /// nearest the focus first.
    activations: VecDeque<RigidBodyHandle>,
    /// Fixed rests of jointed instances to hand out with the next poses.
    rests: Vec<PoseUpdate>,
    /// Breakable joints and the force (newtons) past which they break.
    breakers: Vec<(ImpulseJointHandle, f32)>,
    /// [`AFTER_STEP_BODIES`] (tests shrink it).
    after_step_bodies: usize,
    /// Lists [`CollisionWorld::after_step`] fills every step, kept so as
    /// not to allocate them anew.
    after_step_scratch: AfterStepScratch,
    /// The actors' ragdolls by key ([`CollisionWorld::add_ragdoll`]).
    ragdolls: HashMap<u64, ragdoll::Ragdoll>,
    /// Saved states of bodies whose instance is not in the world yet
    /// ([`CollisionWorld::restore_bodies`]).
    restored_bodies: HashMap<u64, saved::Restored<Vec<BodyState>>>,
    /// Saved poses of ragdolls not made yet
    /// ([`CollisionWorld::restore_ragdolls`]).
    restored_ragdolls: HashMap<u64, saved::Restored<RagdollState>>,
    /// Skeletons' ragdolls by path, read once.
    skeletons: HashMap<String, Arc<ragdoll::SkeletonRig>>,
    /// Pushes for ragdolls yet to be made ([`CollisionWorld::push_ragdoll`])
    /// and the step each was last given at.
    pending_pushes: HashMap<u64, ragdoll::Push>,
    /// Ragdolls' falls ended and not yet taken
    /// ([`CollisionWorld::take_ragdoll_falls`]).
    ragdoll_falls: Vec<(u64, f32)>,
    /// Actors whose severed head a save made again
    /// ([`CollisionWorld::take_restored_heads`]).
    restored_heads: Vec<u64>,
    /// Actors whose severed head a loaded save did not have
    /// ([`CollisionWorld::take_dropped_heads`]).
    dropped_heads: Vec<u64>,
    /// A load posed the ragdolls anew ([`CollisionWorld::take_reposed`]).
    reposed: bool,
    /// Where models are read from (the skeletons, read here).
    source: ModelSource,
}

/// The pose of a hull's collider: at the feet, turned to `yaw`.
fn hull_pose(feet: Vec3, yaw: f32) -> Pose {
    let q = Quat::from_rotation_z(yaw - std::f32::consts::FRAC_PI_2);
    let r = Rotation::from_xyzw(q.x, q.y, q.z, q.w);
    Pose::from_parts(havok_point(feet), r)
}

/// The collider of an actor at `feet`: its hull, else its capsule.
fn actor_shape(
    feet: Vec3,
    radius: f32,
    height: f32,
    hull: Option<&(Arc<Hull>, f32)>,
) -> (SharedShape, Pose) {
    let Some((hull, yaw)) = hull else {
        return capsule(feet, radius, height);
    };
    let local = |v: Vec3| Vector::new(to_havok(v.x), to_havok(v.y), to_havok(v.z));
    let parts = hull
        .parts()
        .iter()
        .map(|p| {
            let shape = SharedShape::capsule(local(p.a), local(p.b), to_havok(p.radius));
            (Pose::IDENTITY, shape)
        })
        .collect();
    (SharedShape::compound(parts), hull_pose(feet, *yaw))
}

/// A character's capsule (see [`CollisionWorld::set_actor`]).
struct ActorCapsule {
    handle: ColliderHandle,
    /// Game units.
    feet: Vec3,
    radius: f32,
    height: f32,
    /// What others meet in place of the upright capsule, and the yaw it
    /// is turned by ([`CollisionWorld::set_actor_hull`]).
    hull: Option<(Arc<Hull>, f32)>,
    /// The skeleton it is posed with, when known
    /// ([`CollisionWorld::set_actor_skeleton`]).
    rig: Option<Arc<ragdoll::SkeletonRig>>,
}

fn pose_of(xf: &Mat4) -> (Pose, f32, Vec3) {
    let (scale, rot, t) = xf.to_scale_rotation_translation();
    let r = Rotation::from_xyzw(rot.x, rot.y, rot.z, rot.w);
    let r = if r.is_finite() { r } else { Rotation::IDENTITY };
    (Pose::from_parts(havok_point(t), r), scale.x.abs(), t)
}

fn quat_of(r: &Rotation) -> Quat {
    Quat::from_xyzw(r.x, r.y, r.z, r.w)
}

/// A pose between `a` and `b`, as a model-to-world matrix at `scale`.
fn drawn(a: &Pose, b: &Pose, alpha: f32, scale: f32) -> Mat4 {
    let t = a.translation.lerp(b.translation, alpha);
    let r = quat_of(&a.rotation).slerp(quat_of(&b.rotation), alpha);
    Mat4::from_scale_rotation_translation(Vec3::splat(scale), r, game_point(t))
}

/// A solid collider with Havok's way of combining two surfaces: the
/// product of their friction and of their restitution (rapier averages by
/// default, which would halve the authored bounce of an item landing on a
/// floor).
/// Set in the `user_data` of a landscape collider, whose low bits are the
/// cell's key (instance colliders carry just their key).
const TERRAIN_TAG: u128 = 1 << 64;
/// Set in the `user_data` of a character capsule, whose low bits are the
/// character's key.
const ACTOR_TAG: u128 = 1 << 65;

fn is_actor(c: &Collider) -> bool {
    c.user_data & ACTOR_TAG != 0
}

/// The shape and centre (Havok units) of a capsule standing at `feet`.
fn capsule(feet: Vec3, radius: f32, height: f32) -> (SharedShape, Pose) {
    let r = to_havok(radius).max(0.01);
    let half = (to_havok(height) * 0.5 - r).max(0.0);
    let centre = havok_point(feet) + Vector::new(0.0, 0.0, to_havok(height) * 0.5);
    (
        SharedShape::capsule_z(half, r),
        Pose::from_translation(centre),
    )
}

fn solid(shape: SharedShape, friction: f32, restitution: f32) -> ColliderBuilder {
    ColliderBuilder::new(shape)
        .friction(friction)
        .restitution(restitution)
        .friction_combine_rule(CoefficientCombineRule::Multiply)
        .restitution_combine_rule(CoefficientCombineRule::Multiply)
}

/// Thinnest a body counts as for its inertia (Havok metres, half): a
/// board with no thickness of its own.
const MIN_HALF_THICKNESS: f32 = 0.01;

/// The mass properties of a simulated body of `mass` kilograms: the
/// density that gives its shape that mass (the inertia is the shape's).
/// A shape with no volume of its own (a sign board: a flat hull whose
/// thickness is all convex radius, which rapier's hull mass leaves out)
/// gets those of its bounding box, at least [`MIN_HALF_THICKNESS`] thick.
/// `None` only for a mass that is not a positive number.
fn body_mass(shape: &SharedShape, mass: f32) -> Option<MassProperties> {
    if !(mass.is_finite() && mass > 0.0) {
        return None;
    }
    let volume = shape.mass_properties(1.0).mass();
    if volume.is_finite() && volume > 1e-6 {
        return Some(shape.mass_properties(mass / volume));
    }
    let aabb = shape.compute_local_aabb();
    let half = (aabb.half_extents()).max(Vector::splat(MIN_HALF_THICKNESS));
    if !half.is_finite() {
        return None;
    }
    let boxed = MassProperties::from_cuboid(1.0, half);
    let mut props = MassProperties::from_cuboid(mass / boxed.mass(), half);
    props.local_com = aabb.center();
    Some(props)
}

/// Widest angular limit kept (radians): rapier's limits on two swing
/// axes at once are unstable near a right angle.
const MAX_SWING: f32 = std::f32::consts::FRAC_PI_2 - 0.05;

/// The rapier joint for `j` (frames in each body's frame, which is the
/// model's at rest). Havok's ragdoll cone (around X, cut by the plane
/// cones) is approximated by limits on the two swing axes: Y within the
/// cone, Z within the cone and the plane range. A joint's friction is a
/// motor that holds its free axes still with at most that torque (or
/// force, on a rail). TODO(unverified): Havok's sign convention for hinge
/// angles, and its cone shape.
fn joint(j: &JointShape) -> GenericJoint {
    use rapier3d::prelude::MotorModel;
    let clamp = |l: [f32; 2]| [l[0].max(-MAX_SWING), l[1].min(MAX_SWING)];
    let mut b = match j.kind {
        JointKind::Ball => GenericJointBuilder::new(JointAxesMask::LOCKED_SPHERICAL_AXES),
        JointKind::Hinge { limits } => {
            let b = GenericJointBuilder::new(JointAxesMask::LOCKED_REVOLUTE_AXES);
            match limits {
                Some(l) => b.limits(JointAxis::AngX, l),
                None => b,
            }
        }
        JointKind::Ragdoll { cone, plane, twist } => {
            let cone = cone.min(MAX_SWING);
            let plane = [plane[0].max(-cone), plane[1].min(cone)];
            let plane = if plane[0] <= plane[1] {
                plane
            } else {
                [0.0; 2]
            };
            GenericJointBuilder::new(JointAxesMask::LOCKED_SPHERICAL_AXES)
                .limits(JointAxis::AngX, twist)
                .limits(JointAxis::AngY, clamp([-cone, cone]))
                .limits(JointAxis::AngZ, plane)
        }
        JointKind::Rail { limits } => {
            GenericJointBuilder::new(JointAxesMask::LOCKED_PRISMATIC_AXES)
                .limits(JointAxis::LinX, limits)
        }
        JointKind::Spring { length } => GenericJointBuilder::new(JointAxesMask::empty())
            .coupled_axes(JointAxesMask::LIN_AXES)
            .limits(JointAxis::LinX, [length, length]),
    };
    b = b
        .local_frame1(j.frame_a)
        .local_frame2(j.frame_b)
        .contacts_enabled(false);
    let free: &[JointAxis] = match j.kind {
        JointKind::Hinge { .. } => &[JointAxis::AngX],
        JointKind::Ragdoll { .. } | JointKind::Ball => {
            &[JointAxis::AngX, JointAxis::AngY, JointAxis::AngZ]
        }
        JointKind::Rail { .. } => &[JointAxis::LinX],
        JointKind::Spring { .. } => &[],
    };
    if j.friction > 0.0 {
        for &axis in free {
            b = b
                .motor_model(axis, MotorModel::ForceBased)
                .motor_velocity(axis, 0.0, 1.0e3)
                .motor_max_force(axis, j.friction);
        }
    }
    if let Some(s) = j.strength.filter(|s| *s < 1.0) {
        let d = SpringCoefficients::<f32>::joint_defaults();
        b = b.softness(SpringCoefficients {
            natural_frequency: d.natural_frequency * s.max(1.0e-3),
            damping_ratio: d.damping_ratio,
        });
    }
    b.build()
}

/// Keeps the parts of a jointed instance (its bodies and its fixed
/// colliders, which carry the hook) from colliding with one another.
struct Hooks;

impl PhysicsHooks for Hooks {
    fn filter_contact_pair(&self, ctx: &PairFilterContext) -> Option<SolverFlags> {
        let owner = |h| {
            ctx.colliders
                .get(h)
                .and_then(|c| u64::try_from(c.user_data).ok())
                .map(instance_of)
        };
        match (owner(ctx.collider1), owner(ctx.collider2)) {
            (Some(a), Some(b)) if a == b => None,
            _ => Some(SolverFlags::default()),
        }
    }
}

fn is_enabled(_: ColliderHandle, c: &Collider) -> bool {
    c.is_enabled()
}

/// Whether `body` has an active contact with a collider whose body (if it
/// has one) and its speed (nothing, for none) pass `test`.
fn touches(
    physics: &PhysicsWorld,
    body: &rapier3d::prelude::RigidBody,
    mut test: impl FnMut(Option<RigidBodyHandle>, f32) -> bool,
) -> bool {
    body.colliders().iter().any(|&mine| {
        let mut pairs = physics.narrow_phase.contact_pairs_with(mine);
        pairs.any(|p| {
            let other = if p.collider1 == mine {
                p.collider2
            } else {
                p.collider1
            };
            let parent = physics.colliders.get(other).and_then(|c| c.parent());
            let other = parent.and_then(|h| physics.bodies.get(h));
            p.has_any_active_contact() && test(parent, other.map_or(0.0, |o| o.linvel().length()))
        })
    })
}

fn is_solid_world(_: ColliderHandle, c: &Collider) -> bool {
    c.is_enabled() && !is_actor(c)
}

/// [`is_world_or_player`] without the open doors' leaves: what a
/// squeezing actor meets.
fn is_world_or_player(_: ColliderHandle, c: &Collider) -> bool {
    c.is_enabled()
        && !is_open_leaf(c)
        && (!is_actor(c) || c.user_data == ACTOR_TAG | u128::from(PLAYER))
}

/// What an actor's queries meet: everything but the open doors' leaves.
fn is_in_an_actors_way(_: ColliderHandle, c: &Collider) -> bool {
    c.is_enabled() && !is_open_leaf(c)
}

fn is_open_leaf(c: &Collider) -> bool {
    c.collision_groups().memberships == OPEN_LEAF
}

impl CollisionWorld {
    /// A world loading models through `source` on `threads` workers; the
    /// character collides with the layers in `character`, and the vanilla
    /// trigger layers among them report it.
    pub fn new(source: ModelSource, threads: usize, character: LayerMask) -> CollisionWorld {
        CollisionWorld::with_layers(source, threads, Layers::new(character))
    }

    /// [`CollisionWorld::new`] with the trigger layers given (read from
    /// the `COLL` records by the game).
    pub fn with_layers(source: ModelSource, threads: usize, layers: Layers) -> CollisionWorld {
        let mut physics = PhysicsWorld::new();
        physics.gravity = Vector::new(0.0, 0.0, -GRAVITY);
        physics.integration_parameters.dt = STEP;
        CollisionWorld {
            water: HashMap::new(),
            physics,
            loader: Loader::new(Arc::clone(&source), threads, layers),
            source,
            models: HashMap::new(),
            entries: Vec::new(),
            by_key: HashMap::new(),
            next_anonymous: 0,
            prefetched: HashSet::new(),
            terrain: HashMap::new(),
            terrain_ready: VecDeque::new(),
            ready_queue: VecDeque::new(),
            step_times: VecDeque::new(),
            steps: 0,
            build_time: Duration::ZERO,
            failures: Vec::new(),
            triangles: 0,
            focus: Vec3::ZERO,
            max_active: MAX_ACTIVE_BODIES,
            strict_order: false,
            bodies: HashMap::new(),
            dirty: HashSet::new(),
            promoted: Vec::new(),
            active_now: 0,
            peak_active: 0,
            events: Vec::new(),
            inside: HashMap::new(),
            doors_watched: Vec::new(),
            actors: HashMap::new(),
            activations: VecDeque::new(),
            rests: Vec::new(),
            breakers: Vec::new(),
            after_step_bodies: AFTER_STEP_BODIES,
            after_step_scratch: AfterStepScratch::default(),
            ragdolls: HashMap::new(),
            restored_bodies: HashMap::new(),
            restored_ragdolls: HashMap::new(),
            skeletons: HashMap::new(),
            pending_pushes: HashMap::new(),
            ragdoll_falls: Vec::new(),
            restored_heads: Vec::new(),
            dropped_heads: Vec::new(),
            reposed: false,
        }
    }

    fn request(&mut self, key: &ModelKey) {
        if !self.models.contains_key(key) {
            self.models.insert(key.clone(), ModelState::Pending);
            self.loader.send(Job::Model(key.clone()));
        }
    }

    /// Mirrors one placed instance of `model` (its world transform, game
    /// units, uniform scale) that nothing will refer to again.
    pub fn add_instance(&mut self, model: &str, xf: Mat4) {
        let key = ANONYMOUS | self.next_anonymous;
        self.next_anonymous = (self.next_anonymous + 1) & !ANONYMOUS;
        self.insert_instance(key, model, xf);
    }

    /// Mirrors the instance `key` (below [`ANONYMOUS`]) of `model`, which
    /// replaces any instance with that key. Returns the draw ids of the
    /// instance it replaced when that was a simulated body (whose drawing
    /// the caller has to drop).
    pub fn add_reference(&mut self, key: u64, model: &str, xf: Mat4) -> Vec<u64> {
        let key = instance_of(key & !ANONYMOUS);
        let (replaced, wake) = self.remove_keys(&[key]);
        self.insert_instance(key, model, xf);
        // What rested on the old instance wakes once the new one collides.
        match self.by_key.get(&key).and_then(|&i| self.entries.get_mut(i)) {
            Some(e) if e.state == EntryState::Waiting => e.wake_on_insert = wake,
            _ => self.wake_handles(wake),
        }
        replaced
    }

    /// [`CollisionWorld::add_instance`] of a static (a `STAT` record's
    /// reference): a body its model would move stands where it is placed.
    /// Statics do not move under Havok (CK wiki "Bethesda Tutorial
    /// Clutter").
    pub fn add_static_instance(&mut self, model: &str, xf: Mat4) {
        self.add_instance(model, xf);
        if let Some(e) = self.entries.last_mut() {
            e.still = true;
        }
    }

    /// [`CollisionWorld::add_reference`] of a static (see
    /// [`CollisionWorld::add_static_instance`]).
    pub fn add_static_reference(&mut self, key: u64, model: &str, xf: Mat4) -> Vec<u64> {
        let replaced = self.add_reference(key, model, xf);
        let key = instance_of(key & !ANONYMOUS);
        if let Some(e) = (self.by_key.get(&key)).and_then(|&i| self.entries.get_mut(i)) {
            e.still = true;
        }
        replaced
    }

    /// Moves the instance `key` to `xf` (the same scale), its fixed shapes
    /// with it: a reference a script translates. Havok bodies it has stand
    /// as fixed shapes from now on; the draw ids of those that were drawn
    /// apart are returned, for the caller to draw the instance whole again.
    /// Unknown keys and a transform that is not finite do nothing.
    pub fn move_reference(&mut self, key: u64, xf: Mat4) -> Vec<u64> {
        let key = instance_of(key & !ANONYMOUS);
        let (pose, _, position) = pose_of(&xf);
        if !(xf.is_finite() && position.is_finite()) {
            return Vec::new();
        }
        let Some(&i) = self.by_key.get(&key) else {
            return Vec::new();
        };
        let mut drawn = Vec::new();
        let mut entries = std::mem::take(&mut self.entries);
        if let Some(e) = entries.get_mut(i) {
            if !e.still && !e.bodies.is_empty() {
                drawn = self.drawn_ids(e);
                self.remove_physics(e);
                e.rest = None;
                e.state = EntryState::Waiting;
                self.ready_queue.push_back(i);
            }
            e.still = true;
            (e.xf, e.pose, e.position) = (xf, pose, position);
        }
        self.entries = entries;
        let Some(e) = self.entries.get(i) else {
            return drawn;
        };
        let fixed: Vec<ColliderHandle> = e.handles.iter().copied().chain(e.sensor).collect();
        for h in fixed {
            if let Some(c) = self.physics.colliders.get_mut(h) {
                c.set_position(pose);
                self.refresh_aabb(h);
            }
        }
        // The node blocks keep their own poses over the new one.
        self.place_keyed(i);
        drawn
    }

    /// Wakes the placed bodies that waited for entry `i` to be inserted.
    fn wake_waiting_on(&mut self, i: usize) {
        let wake = self
            .entries
            .get_mut(i)
            .map(|e| std::mem::take(&mut e.wake_on_insert))
            .unwrap_or_default();
        self.wake_handles(wake);
    }

    /// Wakes `handles`: a placed body is activated, a sleeping one woken.
    fn wake_handles(&mut self, handles: Vec<RigidBodyHandle>) {
        for h in handles {
            match self.physics.bodies.get_mut(h) {
                Some(b) if b.is_fixed() => self.activate_handle(h),
                Some(b) => {
                    b.wake_up(true);
                    self.stir(h);
                }
                None => {}
            }
        }
    }

    /// [`DynBody::stir`] of the body `h`.
    fn stir(&mut self, h: RigidBodyHandle) {
        let id = self.physics.bodies.get(h).map(|b| b.user_data);
        if let Some(d) = id
            .and_then(|id| u64::try_from(id).ok())
            .and_then(|id| self.bodies.get_mut(&id))
            .filter(|d| d.handle == h)
        {
            d.stir();
        }
    }

    fn insert_instance(&mut self, key: u64, model: &str, xf: Mat4) {
        let (pose, scale, position) = pose_of(&xf);
        let finite = xf.is_finite() && scale.is_finite() && scale > 1e-6 && position.is_finite();
        let (pose, scale, position) = if finite {
            (pose, scale, position)
        } else {
            (Pose::IDENTITY, 1.0, Vec3::ZERO)
        };
        let mk = ModelKey::new(model, scale);
        let i = self.entries.len();
        self.entries.push(Entry {
            key,
            model: Arc::from(model),
            xf,
            mk: mk.clone(),
            pose,
            scale,
            position,
            // A transform that is not a number has no place to collide at.
            state: if finite {
                EntryState::Waiting
            } else {
                EntryState::Empty
            },
            handles: Vec::new(),
            keyed: Vec::new(),
            traps: Vec::new(),
            poses: Vec::new(),
            sensor: None,
            bodies: Vec::new(),
            body_colliders: Vec::new(),
            joints: Vec::new(),
            anchor: None,
            rest: None,
            enabled: true,
            release: false,
            still: false,
            wake_on_insert: Vec::new(),
            leaves: Vec::new(),
            door: Door::default(),
        });
        self.by_key.insert(key, i);
        if finite {
            self.request(&mk);
            self.ready_queue.push_back(i);
        }
    }

    /// Removes the colliders and body of `e` (not its entry).
    fn remove_physics(&mut self, e: &mut Entry) {
        for h in e.handles.drain(..) {
            self.physics.remove_collider(h);
        }
        e.keyed.clear();
        e.traps.clear();
        let sensor = e.sensor.take();
        if let Some(h) = sensor {
            self.physics.remove_collider(h);
        }
        for j in e.joints.drain(..) {
            self.physics.remove_impulse_joint(j);
            self.breakers.retain(|b| b.0 != j);
        }
        if let Some(h) = e.anchor.take() {
            self.physics.remove_body(h);
        }
        e.body_colliders.clear();
        for (i, h) in e.bodies.drain(..).enumerate() {
            self.physics.remove_body(h);
            let id = draw_id(e.key, i as u64);
            self.bodies.remove(&id);
            self.dirty.remove(&id);
        }
        self.rests.retain(|r| r.key != e.key);
        if sensor.is_some() {
            self.leave_trigger(e.key);
        }
    }

    /// Whoever was inside the trigger `key`, which goes away, leaves it.
    fn leave_trigger(&mut self, key: u64) {
        let mut left = Vec::new();
        self.inside.retain(|&occupant, inside| {
            if inside.remove(&key) {
                left.push(occupant);
            }
            !inside.is_empty()
        });
        left.sort_unstable();
        self.events
            .extend(left.into_iter().map(|occupant| TriggerEvent {
                trigger: key,
                occupant,
                entered: false,
            }));
    }

    /// The draw ids of the simulated bodies of `e` the caller was told
    /// about (a jointed instance's fixed rest included), which it has to
    /// stop drawing when `e` goes. A body nobody was told about has
    /// nothing drawn for it.
    fn drawn_ids(&mut self, e: &Entry) -> Vec<u64> {
        if !self.bodies.get(&e.key).is_some_and(|d| d.announced) {
            return Vec::new();
        }
        if let Some(i) = self.promoted.iter().position(|p| p.key == e.key) {
            self.promoted.swap_remove(i);
            return Vec::new();
        }
        let mut ids: Vec<u64> = (0..e.bodies.len() as u64)
            .map(|i| draw_id(e.key, i))
            .collect();
        if e.rest.is_some() {
            ids.push(draw_id(e.key, REST_PART));
        }
        ids
    }

    /// After entries were removed: their indices shifted.
    fn reindex(&mut self) {
        self.by_key = self
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| (e.key, i))
            .collect();
        self.ready_queue = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.state == EntryState::Waiting)
            .map(|(i, _)| i)
            .collect();
    }

    /// Keeps the anonymous instances `keep` accepts (model, transform,
    /// whether it is a simulated body); the others lose their collision.
    /// Returns the keys of the removed instances that were simulated
    /// bodies, whose drawing the caller has to drop too.
    pub fn retain_instances(
        &mut self,
        mut keep: impl FnMut(&str, &Mat4, bool) -> bool,
    ) -> Vec<u64> {
        let mut entries = std::mem::take(&mut self.entries);
        let mut bodies = Vec::new();
        entries.retain_mut(|e| {
            if !is_anonymous(e.key) || keep(&e.model, &e.xf, !e.bodies.is_empty()) {
                return true;
            }
            bodies.extend(self.drawn_ids(e));
            self.remove_physics(e);
            false
        });
        self.entries = entries;
        self.reindex();
        bodies
    }

    /// Removes the instances `keys` (references added with
    /// [`CollisionWorld::add_reference`]); returns the keys of those that
    /// were simulated bodies. The placed bodies of other references that
    /// rested on or touched them wake (an item taken from under others),
    /// unless more than [`MAX_SUPPORT_WAKE`] references go at once (a
    /// cell unloading).
    pub fn remove_references(&mut self, keys: &[u64]) -> Vec<u64> {
        let (bodies, wake) = self.remove_keys(keys);
        self.wake_handles(wake);
        bodies
    }

    /// Removes the instances `keys`: the keys of those that were simulated
    /// bodies, and the placed bodies that have to wake now they are gone
    /// ([`CollisionWorld::remove_references`]).
    fn remove_keys(&mut self, keys: &[u64]) -> (Vec<u64>, Vec<RigidBodyHandle>) {
        if !keys.iter().any(|k| self.by_key.contains_key(k)) {
            return (Vec::new(), Vec::new());
        }
        let keys: HashSet<u64> = keys.iter().copied().collect();
        // A cell unloading takes what rests on its references with it.
        let mut wake = if keys.len() <= MAX_SUPPORT_WAKE {
            self.supported_by(&keys)
        } else {
            Vec::new()
        };
        let mut entries = std::mem::take(&mut self.entries);
        let mut bodies = Vec::new();
        entries.retain_mut(|e| {
            if !keys.contains(&e.key) {
                return true;
            }
            bodies.extend(self.drawn_ids(e));
            // A replacement that never got in still owes its wakes.
            wake.append(&mut e.wake_on_insert);
            self.remove_physics(e);
            false
        });
        self.entries = entries;
        self.reindex();
        (bodies, wake)
    }

    /// The placed bodies of other references that touch the solid
    /// collision of the references `keys` or rest on it (up to
    /// [`SUPPORT_REACH`] above it): what has to wake when those go, as a
    /// wedge of cheese falls once the wheel under it is taken.
    fn supported_by(&self, keys: &HashSet<u64>) -> Vec<RigidBodyHandle> {
        let margin = to_havok(WAKE_MARGIN);
        let reach = to_havok(SUPPORT_REACH);
        let mut colliders: Vec<ColliderHandle> = Vec::new();
        for k in keys {
            let Some(e) = self.by_key.get(k).and_then(|&i| self.entries.get(i)) else {
                continue;
            };
            colliders.extend(&e.handles);
            for &b in &e.bodies {
                if let Some(b) = self.physics.bodies.get(b) {
                    colliders.extend(b.colliders());
                }
            }
        }
        let filter = QueryFilter::default()
            .exclude_sensors()
            .predicate(&is_enabled);
        let mut wake = Vec::new();
        for c in colliders {
            let Some(mine) = self.physics.colliders.get(c) else {
                continue;
            };
            if mine.is_sensor() || !mine.is_enabled() {
                continue;
            }
            let mut aabb = mine.compute_aabb().loosened(margin);
            aabb.maxs.z += reach;
            for (_, other) in self.physics.intersect_aabb_conservative(aabb, filter) {
                let Some(parent) = other.parent() else {
                    continue;
                };
                let placed = u64::try_from(other.user_data).ok().and_then(|id| {
                    self.bodies
                        .get(&id)
                        .filter(|d| d.handle == parent && !keys.contains(&d.key))
                });
                if placed.is_none() || !mine.collision_groups().test(other.collision_groups()) {
                    continue;
                }
                let probe = reach.max(margin);
                let near = contact(
                    mine.position(),
                    mine.shape(),
                    other.position(),
                    other.shape(),
                    probe,
                );
                if matches!(near, Ok(Some(ct)) if ct.dist <= margin || ct.normal1.z > 0.7) {
                    wake.push(parent);
                }
            }
        }
        wake.sort_unstable_by_key(|h| h.into_raw_parts());
        wake.dedup();
        wake
    }

    /// Turns the collision of the instance `key` (fixed colliders and
    /// trigger volume) on or off: a disabled reference has none. A
    /// simulated body is not affected. Applies to colliders still being
    /// built, too. Unknown keys do nothing.
    pub fn set_collision_enabled(&mut self, key: u64, enabled: bool) {
        let Some(&i) = self.by_key.get(&key) else {
            return;
        };
        if let Some(e) = self.entries.get_mut(i) {
            e.enabled = enabled;
        }
        self.enable(i);
    }

    /// Tells the door `key` whether it can be gone through (it is open,
    /// or still swinging shut) and whether its leaves are at the pose
    /// given to [`CollisionWorld::set_node_poses`].
    ///
    /// A model with leaves ([`Part::swings`](crate::Part)) keeps the rest
    /// of itself solid throughout; its leaves are solid where the pose has
    /// them, and are off only while the door can be gone through and no
    /// pose is known. A model without loses all its collision while it can
    /// be gone through. Applies to colliders still being built, too.
    ///
    /// A leaf that would move into a character gives way instead: it is
    /// off until nobody stands in it, so no one is crushed, thrown or shut
    /// into it. TODO(unverified): what the original does with one in a
    /// door's way.
    ///
    /// While the door can be gone through, actors' controllers pass its
    /// leaves: their paths run through doorways the navmesh does not cut,
    /// and some would run into an open leaf. TODO(unverified): how the
    /// original's actors get past one.
    pub fn set_door(&mut self, key: u64, passable: bool, posed: bool) {
        let Some(&i) = self.by_key.get(&key) else {
            return;
        };
        if let Some(e) = self.entries.get_mut(i) {
            e.door.passable = passable;
            e.door.posed = posed;
        }
        self.enable(i);
    }

    /// Switches the colliders of entry `i` as it is enabled and as its
    /// door stands, and keeps it watched while a leaf gives way or has
    /// just moved.
    fn enable(&mut self, i: usize) {
        let Some(e) = self.entries.get(i) else {
            return;
        };
        let (key, door) = (e.key, e.door);
        let through = e.leaves.is_empty() && door.passable;
        let frame = e.enabled && !through;
        let leaf = e.enabled && (door.posed || !door.passable);
        let mut held = false;
        for h in e.handles.iter().copied().chain(e.sensor) {
            let swings = e.leaves.contains(&h);
            let mut on = if swings { leaf } else { frame };
            if swings && on {
                let off = self
                    .physics
                    .colliders
                    .get(h)
                    .is_some_and(|c| !c.is_enabled());
                if (off || door.watch > 0) && self.meets_character(h, off) {
                    on = false;
                    held = true;
                }
            }
            if let Some(c) = self.physics.colliders.get_mut(h) {
                if c.is_enabled() != on {
                    c.set_enabled(on);
                }
                let groups = c.collision_groups();
                if swings && !groups.memberships.is_empty() {
                    let memberships = if door.passable { OPEN_LEAF } else { Group::ALL };
                    if groups.memberships != memberships {
                        c.set_collision_groups(InteractionGroups {
                            memberships,
                            ..groups
                        });
                    }
                }
            }
        }
        if (held || door.watch > 0) && !self.doors_watched.contains(&key) {
            self.doors_watched.push(key);
        }
    }

    /// Whether a character's capsule is in the collider `h`: deep enough
    /// that it was not walked up to, or at all for one already `off`.
    fn meets_character(&self, h: ColliderHandle, off: bool) -> bool {
        let Some(leaf) = self.physics.colliders.get(h) else {
            return false;
        };
        let deep = if off { 0.0 } else { to_havok(LEAF_GIVES) };
        let near = leaf.compute_aabb();
        self.actors.values().any(|a| {
            self.physics.colliders.get(a.handle).is_some_and(|body| {
                near.intersects(&body.compute_aabb())
                    && matches!(
                        contact(
                            leaf.position(),
                            leaf.shape(),
                            body.position(),
                            body.shape(),
                            0.0,
                        ),
                        Ok(Some(c)) if c.dist < -deep
                    )
            })
        })
    }

    /// One step for the doors whose leaves give way or have just moved.
    fn step_leaves(&mut self) {
        for key in std::mem::take(&mut self.doors_watched) {
            let Some(&i) = self.by_key.get(&key) else {
                continue;
            };
            if let Some(e) = self.entries.get_mut(i) {
                e.door.watch = e.door.watch.saturating_sub(1);
            }
            self.enable(i);
        }
    }

    /// Moves the colliders of the instance `key` as its nodes
    /// have moved: per node block, a transform in model units (`poses`
    /// lists the ones away from rest). Also for colliders still being
    /// built. Unknown keys do nothing.
    pub fn set_node_poses(&mut self, key: u64, poses: &[(u32, Mat4)]) {
        let Some(&i) = self.by_key.get(&key) else {
            return;
        };
        if let Some(e) = self.entries.get_mut(i) {
            e.poses = poses.to_vec();
        }
        self.place_keyed(i);
    }

    fn place_keyed(&mut self, i: usize) {
        let Some(e) = self.entries.get_mut(i) else {
            return;
        };
        for (h, before) in &mut e.traps {
            if let Some(c) = self.physics.colliders.get(*h) {
                *before = *c.position();
            }
        }
        let (mut swung, mut shifted) = (false, Vec::new());
        for &(node, h) in &e.keyed {
            let delta = e.poses.iter().find(|&&(n, _)| n == node);
            // The shapes are built at the reference's scale already.
            let pose = delta.map_or(e.pose, |&(_, d)| {
                let (_, rotation, translation) = d.to_scale_rotation_translation();
                let d = Mat4::from_rotation_translation(rotation, translation * e.scale);
                if d.is_finite() {
                    let unscaled = e.xf * Mat4::from_scale(Vec3::splat(1.0 / e.scale));
                    pose_of(&(unscaled * d)).0
                } else {
                    e.pose
                }
            });
            let Some(c) = self.physics.colliders.get_mut(h) else {
                continue;
            };
            let moved = *c.position() != pose;
            c.set_position(pose);
            if moved {
                swung |= e.leaves.contains(&h);
                shifted.push(h);
            }
        }
        if swung {
            e.door.watch = LEAF_WATCH;
        }
        // Found where they are now before the next step, too.
        for h in shifted {
            self.refresh_aabb(h);
        }
        if swung {
            self.enable(i);
        }
    }

    /// Loads the collision of `models` (at scale 1) ahead of their
    /// instances, keeping it until the next call.
    pub fn prefetch(&mut self, models: &[String]) {
        self.prefetched = models.iter().map(|m| ModelKey::new(m, 1.0)).collect();
        let keys: Vec<ModelKey> = self.prefetched.iter().cloned().collect();
        for k in &keys {
            self.request(k);
        }
    }

    /// Whether the collision of `model` (at scale 1) is loaded, loading or
    /// failed: something asked for it.
    pub fn knows_model(&self, model: &str) -> bool {
        self.models.contains_key(&ModelKey::new(model, 1.0))
    }

    /// Adds the landscape of a cell (`key` chosen by the caller) whose
    /// south-west corner is `origin`, from 33 × 33 heights (game units),
    /// without the quadrants `hidden` flags (0 south-west, 1 south-east,
    /// 2 north-west, 3 north-east): the cell hides them, so nothing stands
    /// on them.
    pub fn add_terrain(&mut self, key: u64, origin: Vec2, heights: Vec<f32>, hidden: [bool; 4]) {
        self.remove_terrain(key);
        self.terrain.insert(
            key,
            Terrain {
                origin,
                pending: true,
                shape: None,
                handle: None,
            },
        );
        self.loader.send(Job::Terrain {
            key,
            origin,
            heights,
            hidden,
        });
    }

    pub fn remove_terrain(&mut self, key: u64) {
        if let Some(t) = self.terrain.remove(&key)
            && let Some(h) = t.handle
        {
            self.physics.remove_collider(h);
        }
    }

    /// Height (game units) of the landscape under or over `at`, within
    /// `reach` of its height; `None` where there is none (indoors).
    pub fn terrain_height(&self, at: Vec3, reach: f32) -> Option<f32> {
        let land = |h: ColliderHandle, _: &Collider| {
            let mut cells = self.terrain.values();
            cells.any(|t| t.handle == Some(h))
        };
        let from = at + Vec3::Z * reach;
        let ray = Ray::new(havok_point(from), Vector::new(0.0, 0.0, -1.0));
        let queries = self
            .physics
            .query_pipeline_with_filter(QueryFilter::default().predicate(&land));
        let (_, toi) = queries.cast_ray(&ray, to_havok(2.0 * reach), true)?;
        Some(from.z - to_game(toi))
    }

    /// Inserts a fixed shape (Havok units, placed at `at` in game units);
    /// for tests and for bodies built by the caller.
    pub fn insert_shape(&mut self, shape: SharedShape, at: Vec3) -> ColliderHandle {
        let d = Surface::default();
        let c = solid(shape, d.friction, d.restitution)
            .position(Pose::from_translation(havok_point(at)))
            .build();
        self.physics.insert_collider(c, None)
    }

    /// Whether `collider` is a body a character can push.
    pub(crate) fn is_pushable(&self, collider: ColliderHandle) -> bool {
        (self.physics.colliders.get(collider))
            .and_then(|c| c.parent())
            .and_then(|b| self.physics.bodies.get(b))
            .is_some_and(|b| b.is_dynamic())
    }

    /// Takes an [`CollisionWorld::insert_shape`] collider out, or puts it
    /// elsewhere: what the character tests move a floor with.
    #[cfg(test)]
    pub(crate) fn remove_shape(&mut self, handle: ColliderHandle) {
        self.physics.remove_collider(handle);
    }

    #[cfg(test)]
    pub(crate) fn place_shape(&mut self, handle: ColliderHandle, at: Vec3) {
        if let Some(c) = self.physics.colliders.get_mut(handle) {
            c.set_position(Pose::from_translation(havok_point(at)));
        }
        self.refresh_aabb(handle);
    }

    /// Inserts a fixed box (game units): its centre and half sizes.
    pub fn insert_box(&mut self, centre: Vec3, half: Vec3) -> ColliderHandle {
        let shape = SharedShape::cuboid(to_havok(half.x), to_havok(half.y), to_havok(half.z));
        self.insert_shape(shape, centre)
    }

    #[cfg(test)]
    pub(crate) fn insert_collider_for_tests(
        &mut self,
        c: rapier3d::prelude::Collider,
    ) -> ColliderHandle {
        self.physics.insert_collider(c, None)
    }

    /// Where the player is (game units): simulated bodies near it wake,
    /// the ones far from it sleep first.
    pub fn set_focus(&mut self, at: Vec3) {
        self.focus = at;
    }

    /// Changes the bound on awake bodies (tests).
    pub fn set_max_active(&mut self, n: usize) {
        self.max_active = n;
    }

    /// Inserts body `b` of entry `i` as its next part, drawn as `drawn`.
    /// Returns its handle (`None` for a body with no volume).
    fn insert_body(
        &mut self,
        i: usize,
        b: &BodyShape,
        drawn: Arc<str>,
        hooks: ActiveHooks,
        jointed: bool,
    ) -> Option<RigidBodyHandle> {
        let e = self.entries.get(i)?;
        let mut mass = body_mass(&b.shape, b.mass)?;
        if b.centre_of_mass.is_finite() {
            mass.local_com = b.centre_of_mass;
        }
        let key = draw_id(e.key, e.bodies.len() as u64);
        // Fixed until something pushes it (see `CollisionWorld::activate`):
        // like the engine's placed clutter, an item placed inside other
        // geometry stays where it is instead of being thrown out of it (or
        // through it), whatever is inserted around it and when.
        let rb = RigidBodyBuilder::fixed()
            .pose(e.pose)
            .linear_damping(b.params.linear_damping)
            .angular_damping(b.params.angular_damping)
            .gravity_scale(b.params.gravity_factor)
            .ccd_enabled(true)
            // Rapier's own rule put a swinging sign to sleep tilted at a
            // turn of its swing: a jointed body sleeps by this world's
            // rules only (see `JOINT_SETTLE_ANGULAR`).
            .can_sleep(!jointed)
            .user_data(u128::from(key));
        let (pose, scale, model) = (e.pose, e.scale, Arc::clone(&e.model));
        let (original, instance) = (e.xf, e.key);
        let body = self.physics.insert_body(rb);
        let c = solid(b.shape.clone(), b.params.friction, b.params.restitution)
            .mass_properties(mass)
            .active_hooks(hooks)
            .user_data(u128::from(key))
            .build();
        let collider = self.physics.insert_collider(c, Some(body));
        self.bodies.insert(
            key,
            DynBody {
                handle: body,
                key: instance,
                drawn_model: drawn,
                prev: pose,
                curr: pose,
                scale,
                model: Arc::clone(&model),
                placed: pose,
                original,
                announced: false,
                slow_steps: 0,
                anchor: pose,
                still_steps: 0,
                place: pose.translation,
                place_steps: 0,
                jointed,
                guarded: false,
                joint_slow_steps: 0,
                calm_steps: 0,
                damping: (b.params.linear_damping, b.params.angular_damping),
                calmed: false,
                woke: 0,
                seen: 0,
            },
        );
        if let Some(e) = self.entries.get_mut(i) {
            e.bodies.push(body);
            e.body_colliders.push(collider);
        }
        Some(body)
    }

    /// The joints of entry `i` between its `bodies` (by the model's body
    /// index), and to a fixed anchor at the instance's pose for the ones
    /// to the model's fixed frame.
    fn insert_joints(
        &mut self,
        i: usize,
        joints: &[JointShape],
        bodies: &[Option<RigidBodyHandle>],
    ) {
        let Some(e) = self.entries.get(i) else {
            return;
        };
        let pose = e.pose;
        let mut anchor = None;
        let mut handles = Vec::new();
        for j in joints {
            let Some(Some(a)) = bodies.get(j.a).copied() else {
                continue;
            };
            let b = match j.b {
                Some(b) => match bodies.get(b).copied().flatten() {
                    Some(h) => h,
                    None => continue,
                },
                None => *anchor.get_or_insert_with(|| {
                    self.physics
                        .insert_body(RigidBodyBuilder::fixed().pose(pose))
                }),
            };
            let h = self.physics.insert_impulse_joint(a, b, joint(j));
            if let Some(t) = j.breaks_at.filter(|t| *t > 0.0) {
                self.breakers.push((h, t));
            }
            handles.push(h);
        }
        if let Some(e) = self.entries.get_mut(i) {
            e.joints = handles;
            e.anchor = anchor;
        }
    }

    fn insert_entry(&mut self, i: usize, shapes: &ModelShapes) {
        let Some(e) = self.entries.get_mut(i) else {
            return;
        };
        if e.state != EntryState::Waiting {
            return;
        }
        if shapes.is_empty() {
            e.state = EntryState::Empty;
            return;
        }
        let (pose, enabled, key, still) = (e.pose, e.enabled, e.key, e.still);
        // A jointed model's parts do not collide with one another (a sign
        // with its bracket, a wheel with its axle), as Havok's jointed
        // bodies do not.
        // A static's moving bodies stand with the rest of it.
        let split = !shapes.joints.is_empty() && !still;
        let hooks = if split {
            ActiveHooks::FILTER_CONTACT_PAIRS
        } else {
            ActiveHooks::empty()
        };
        // Character-only shapes collide with no simulated body; the
        // character controller's queries still find them.
        let groups = if shapes.character_only {
            InteractionGroups::none()
        } else {
            InteractionGroups::all()
        };
        let mut handles = Vec::new();
        for s in shapes.shapes() {
            let c = solid(
                s.clone(),
                shapes.surface.friction,
                shapes.surface.restitution,
            )
            .position(pose)
            .collision_groups(groups)
            .active_hooks(hooks)
            .enabled(enabled)
            .user_data(u128::from(key))
            .build();
            handles.push(self.physics.insert_collider(c, None));
        }
        let mut keyed = Vec::new();
        let mut traps = Vec::new();
        let mut leaves = Vec::new();
        for (k, (node, _, s)) in shapes.keyed.iter().enumerate() {
            let c = solid(
                s.clone(),
                shapes.surface.friction,
                shapes.surface.restitution,
            )
            .position(pose)
            .collision_groups(groups)
            .active_hooks(hooks)
            .enabled(enabled)
            .user_data(u128::from(key))
            .build();
            let h = self.physics.insert_collider(c, None);
            handles.push(h);
            keyed.push((*node, h));
            if shapes.leaves.binary_search(&k).is_ok() {
                leaves.push(h);
            }
            // The list is in order.
            if shapes.trap.binary_search(&k).is_ok() {
                traps.push((h, pose));
            }
        }
        for b in shapes.bodies.iter().filter(|_| still) {
            let c = solid(b.shape.clone(), b.params.friction, b.params.restitution)
                .position(pose)
                .collision_groups(groups)
                .enabled(enabled)
                .user_data(u128::from(key))
                .build();
            handles.push(self.physics.insert_collider(c, None));
        }
        let sensor = shapes.sensor.as_ref().map(|s| {
            let c = ColliderBuilder::new(s.clone())
                .position(pose)
                .sensor(true)
                .enabled(enabled)
                // Nothing collides with it: only queries find it.
                .collision_groups(InteractionGroups::none())
                .user_data(u128::from(key))
                .build();
            self.physics.insert_collider(c, None)
        });
        if let Some(e) = self.entries.get_mut(i) {
            e.handles = handles;
            e.keyed = keyed;
            e.leaves = leaves;
            e.traps = traps;
            e.sensor = sensor;
            e.state = EntryState::Inserted;
        }
        self.place_keyed(i);
        self.enable(i);
        let Some(model) = self.entries.get(i).map(|e| Arc::clone(&e.model)) else {
            return;
        };
        // The bodies that can be simulated; the nodes of the others stay
        // in the fixed rest, drawn.
        let kept: Vec<bool> = shapes
            .bodies
            .iter()
            .map(|b| !still && body_mass(&b.shape, b.mass).is_some())
            .collect();
        let nodes: Vec<u32> = shapes
            .bodies
            .iter()
            .zip(&kept)
            .filter_map(|(b, k)| k.then_some(b.node))
            .collect();
        let mut bodies = Vec::new();
        for (b, &k) in shapes.bodies.iter().zip(&kept) {
            if !k {
                bodies.push(None);
                continue;
            }
            let drawn = if split {
                Arc::from(part_model(&model, Some(b.node), &nodes))
            } else {
                Arc::clone(&model)
            };
            bodies.push(self.insert_body(i, b, drawn, hooks, split));
        }
        if split {
            if let Some(e) = self.entries.get_mut(i) {
                e.rest = Some(Arc::from(part_model(&model, None, &nodes)));
            }
            self.insert_joints(i, &shapes.joints, &bodies);
        }
        // A save's state for these bodies.
        if self.restored_bodies.contains_key(&key) {
            self.apply_restored_bodies(key);
        }
    }

    fn apply(&mut self, done: Done) {
        match done {
            Done::Model { key, shapes, took } => {
                self.build_time += took;
                let state = match shapes {
                    Ok(s) => {
                        self.triangles += s.triangles;
                        ModelState::Ready(s)
                    }
                    Err(e) => {
                        self.failures.push((key.path.clone(), e));
                        ModelState::Failed
                    }
                };
                if let Some(slot) = self.models.get_mut(&key) {
                    *slot = state;
                }
            }
            Done::Terrain { key, shape, took } => {
                self.build_time += took;
                let Some(t) = self.terrain.get_mut(&key) else {
                    return;
                };
                if !t.pending || t.shape.is_some() {
                    return;
                }
                match shape {
                    Some(s) => {
                        t.shape = Some(s);
                        self.terrain_ready.push_back(key);
                    }
                    None => t.pending = false,
                }
            }
        }
    }

    /// Applies finished builds and inserts ready instances and landscape
    /// for at most `budget` (always at least [`MIN_INSERTS`] when there is
    /// work). Never blocks.
    pub fn update(&mut self, budget: Duration) {
        let done: Vec<Done> = self.loader.poll().collect();
        for d in done {
            self.apply(d);
        }
        self.insert_ready(budget);
        self.evict();
    }

    fn insert_terrain(&mut self, key: u64) {
        let Some(t) = self.terrain.get_mut(&key) else {
            return;
        };
        t.pending = false;
        if let Some(s) = t.shape.take() {
            let d = Surface::default();
            let c = solid(s, d.friction, d.restitution)
                .user_data(TERRAIN_TAG | u128::from(key))
                .build();
            t.handle = Some(self.physics.insert_collider(c, None));
        }
    }

    fn insert_ready(&mut self, budget: Duration) {
        let t = Instant::now();
        let mut n = 0usize;
        let spent = |n: usize| n >= MIN_INSERTS && t.elapsed() >= budget;
        if self.strict_order {
            self.terrain_ready.make_contiguous().sort_unstable();
        }
        // Ground first: what stands on it needs it.
        while let Some(key) = self.terrain_ready.pop_front() {
            if spent(n) {
                self.terrain_ready.push_front(key);
                break;
            }
            self.insert_terrain(key);
            n += 1;
        }
        let mut still_waiting = VecDeque::new();
        while let Some(i) = self.ready_queue.pop_front() {
            if spent(n) {
                self.ready_queue.push_front(i);
                break;
            }
            let Some(e) = self.entries.get(i) else {
                continue;
            };
            if e.state != EntryState::Waiting {
                continue;
            }
            match self.models.get(&e.mk) {
                Some(ModelState::Ready(s)) => {
                    let s = Arc::clone(s);
                    self.insert_entry(i, &s);
                    self.wake_waiting_on(i);
                    let release = self.entries.get_mut(i).filter(|e| e.release);
                    if let Some(key) = release.map(|e| {
                        e.release = false;
                        e.key
                    }) {
                        self.fall(key);
                    }
                    n += 1;
                }
                Some(ModelState::Failed) | None => {
                    if let Some(e) = self.entries.get_mut(i) {
                        e.state = EntryState::Empty;
                    }
                    self.wake_waiting_on(i);
                }
                Some(ModelState::Pending) if self.strict_order => {
                    // Nothing after it goes in first.
                    self.ready_queue.push_front(i);
                    break;
                }
                Some(ModelState::Pending) => still_waiting.push_back(i),
            }
        }
        self.ready_queue.extend(still_waiting);
    }

    /// Drops shapes no instance or prefetch uses when too many pile up.
    fn evict(&mut self) {
        if self.models.len() <= SPARE_MODELS + self.entries.len() {
            return;
        }
        let used: HashSet<&ModelKey> = self
            .entries
            .iter()
            .map(|e| &e.mk)
            .chain(self.prefetched.iter())
            .collect();
        let drop: Vec<ModelKey> = self
            .models
            .iter()
            .filter(|(k, s)| !matches!(s, ModelState::Pending) && !used.contains(k))
            .map(|(k, _)| k.clone())
            .collect();
        for k in drop {
            self.models.remove(&k);
        }
    }

    /// Blocks until every requested build is applied and inserted, or
    /// `timeout` passes (tests and headless runs only). Returns whether
    /// everything settled.
    pub fn settle(&mut self, timeout: Duration) -> bool {
        let t = Instant::now();
        self.strict_order = true;
        let done = self.settle_loop(t, timeout);
        self.strict_order = false;
        done
    }

    fn settle_loop(&mut self, t: Instant, timeout: Duration) -> bool {
        loop {
            self.update(Duration::from_secs(1));
            let pending = self
                .models
                .values()
                .any(|s| matches!(s, ModelState::Pending))
                || self.terrain.values().any(|t| t.pending);
            if !pending && self.ready_queue.is_empty() && self.terrain_ready.is_empty() {
                // Let the broad phase see the new colliders (a world with
                // bodies gets there with its next step: rapier needs a
                // step to put new bodies in an island).
                if self.bodies.is_empty() {
                    self.physics.detect_collisions(&(), &());
                }
                return true;
            }
            let left = timeout.saturating_sub(t.elapsed());
            if left.is_zero() {
                return false;
            }
            if let Some(d) = self.loader.wait(left.min(Duration::from_millis(50))) {
                self.apply(d);
            }
        }
    }

    /// Instances within `radius` (game units, horizontal) of `at` whose
    /// collision is not in the world yet, plus landscape cells there still
    /// building.
    pub fn pending_near(&self, at: Vec3, radius: f32) -> usize {
        let near = |p: Vec2| p.distance_squared(at.truncate()) <= radius * radius;
        let entries = self
            .entries
            .iter()
            .filter(|e| e.state == EntryState::Waiting && near(e.position.truncate()))
            .count();
        let cell = 4096.0;
        let terrain = self
            .terrain
            .values()
            .filter(|t| {
                t.pending && {
                    let lo = t.origin - Vec2::splat(radius);
                    let hi = t.origin + Vec2::splat(cell + radius);
                    let p = at.truncate();
                    p.cmpge(lo).all() && p.cmple(hi).all()
                }
            })
            .count();
        entries + terrain
    }

    /// Whether everything within `radius` of `at` collides already.
    pub fn resident_around(&self, at: Vec3, radius: f32) -> bool {
        self.pending_near(at, radius) == 0
    }

    /// Runs one fixed step of [`STEP`] seconds.
    pub fn step(&mut self) {
        let t = Instant::now();
        self.activate_queued();
        self.wake_ahead();
        self.step_leaves();
        self.physics.step_with_events(&Hooks, &());
        self.break_joints();
        self.after_step();
        self.settle_ragdolls();
        self.step_falls();
        let took = t.elapsed();
        self.steps += 1;
        self.expire_restored();
        self.expire_pushes();
        if self.step_times.len() == STEP_SAMPLES {
            self.step_times.pop_front();
        }
        self.step_times.push_back(took);
    }

    /// Wakes up to [`ACTIVATIONS_PER_STEP`] of the bodies
    /// [`CollisionWorld::activate_all`] queued.
    fn activate_queued(&mut self) {
        for _ in 0..ACTIVATIONS_PER_STEP {
            let Some(h) = self.activations.pop_front() else {
                break;
            };
            self.activate_handle(h);
        }
    }

    /// Breakable joints pulled harder than their threshold in the last
    /// step break (go away). TODO(unverified): Havok's threshold is taken
    /// as a force in newtons, compared with the joint's linear impulse
    /// over the step.
    fn break_joints(&mut self) {
        if self.breakers.is_empty() {
            return;
        }
        let mut broken = Vec::new();
        for &(h, threshold) in &self.breakers {
            let Some(j) = self.physics.impulse_joints.get(h) else {
                broken.push(h);
                continue;
            };
            let i = j.impulses;
            let force = (i[0] * i[0] + i[1] * i[1] + i[2] * i[2]).sqrt() / STEP;
            if force > threshold {
                broken.push(h);
            }
        }
        for h in broken {
            self.breakers.retain(|b| b.0 != h);
            self.physics.remove_impulse_joint(h);
            for e in &mut self.entries {
                e.joints.retain(|j| *j != h);
            }
        }
    }

    /// Wakes the placed bodies that the awake ones are about to touch: the
    /// Havok rule that a moving body wakes what it runs into, and that what
    /// rests on a body wakes when that body moves (the bowl the plate sits
    /// on is pushed away). It looks along each awake body's motion over the
    /// step (its shape swept by its velocity), so the body it reaches is
    /// awake for the step the touch happens in (waking it afterwards would
    /// let the mover bounce off it as if it were fixed), however fast it
    /// goes. One hop per step: a pile wakes from the touched body outward,
    /// a layer a step, for as long as something in it moves. Only the
    /// awake bodies are looked at; those slower than the settling speeds
    /// ([`SETTLE_LINEAR`], [`SETTLE_ANGULAR`]) every [`SLOW_WAKE_STEPS`] steps.
    ///
    /// A placed body resting on a moving one wakes even when it floats a
    /// little above it (up to [`SUPPORT_REACH`]).
    ///
    /// A pair that overlaps deeper than [`WAKE_DEPTH`] does not wake: that
    /// is items placed inside one another (a broom through a plate), which
    /// the plugin put there and which would be thrown apart. The awake
    /// body is pushed out of it by the fixed one alone, and the fixed one
    /// wakes if they end up touching with less depth. Only colliders that
    /// interact by layer count, and sensors never do.
    fn wake_ahead(&mut self) {
        let depth = to_havok(WAKE_DEPTH);
        let margin = to_havok(WAKE_MARGIN);
        let reach = to_havok(SUPPORT_REACH);
        let mut wake: Vec<(u64, RigidBodyHandle)> = Vec::new();
        for (h, body) in self.physics.active_bodies() {
            if !body.is_dynamic() {
                continue;
            }
            let tracked = u64::try_from(body.user_data)
                .ok()
                .is_some_and(|id| self.bodies.get(&id).is_some_and(|d| d.handle == h));
            if !tracked {
                continue;
            }
            let moving =
                body.linvel().length() >= SETTLE_LINEAR || body.angvel().length() >= SETTLE_ANGULAR;
            // A body slower than the settling speeds (most of a settling
            // heap) looks every SLOW_WAKE_STEPS steps only, that many
            // steps ahead: a slow slide still wakes what it runs into, in
            // time, for a fraction of the cost. It wakes nothing resting
            // on it (it is not carrying anything away).
            let ahead = if moving {
                body.linvel() * STEP
            } else {
                let turn = (self.steps + u64::from(h.into_raw_parts().0)) % SLOW_WAKE_STEPS;
                if turn != 0 {
                    continue;
                }
                body.linvel() * (STEP * SLOW_WAKE_STEPS as f32)
            };
            // Only fixed bodies can be woken: in a heap of awake bodies
            // the query finds next to nothing.
            let filter = QueryFilter::from(QueryFilterFlags::ONLY_FIXED)
                .exclude_sensors()
                .exclude_rigid_body(h)
                .predicate(&is_enabled);
            for &c in body.colliders() {
                let Some(mine) = self.physics.colliders.get(c) else {
                    continue;
                };
                if mine.is_sensor() {
                    continue;
                }
                let pose = *mine.position();
                let mut end = pose;
                end.translation += ahead;
                let mut aabb = mine
                    .shape()
                    .compute_aabb(&pose)
                    .merged(&mine.shape().compute_aabb(&end))
                    .loosened(margin);
                if moving {
                    aabb.maxs.z += reach;
                }
                for (_, other) in self.physics.intersect_aabb_conservative(aabb, filter) {
                    let Some(parent) = other.parent() else {
                        continue;
                    };
                    let Some((key, placed)) = u64::try_from(other.user_data)
                        .ok()
                        .and_then(|k| self.bodies.get(&k).map(|p| (k, p)))
                    else {
                        continue;
                    };
                    let fixed = self
                        .physics
                        .bodies
                        .get(parent)
                        .is_some_and(|b| b.is_fixed());
                    if placed.handle != parent
                        || !fixed
                        || !mine.collision_groups().test(other.collision_groups())
                    {
                        continue;
                    }
                    let probe = if moving { reach.max(margin) } else { margin };
                    let now = contact(&pose, mine.shape(), other.position(), other.shape(), probe);
                    let touching = match now {
                        // Placed inside one another: not a collision.
                        Ok(Some(ct)) if ct.dist < -depth => continue,
                        Ok(Some(ct)) => ct.dist <= margin || (moving && ct.normal1.z > 0.7),
                        _ => false,
                    };
                    let swept = || {
                        let opts = ShapeCastOptions {
                            max_time_of_impact: 1.0,
                            target_distance: margin,
                            stop_at_penetration: true,
                            compute_impact_geometry_on_penetration: false,
                        };
                        matches!(
                            cast_shapes(
                                &pose,
                                ahead,
                                mine.shape(),
                                other.position(),
                                Vector::ZERO,
                                other.shape(),
                                opts,
                            ),
                            Ok(Some(_))
                        )
                    };
                    if touching || swept() {
                        wake.push((key, parent));
                    }
                }
            }
        }
        wake.sort_unstable_by_key(|&(k, _)| k);
        wake.dedup_by_key(|w| w.0);
        for (_, h) in wake {
            self.activate_handle(h);
        }
    }

    /// Records the poses of the bodies that moved, puts the settled ones
    /// to sleep and keeps the awake ones within [`MAX_ACTIVE_BODIES`].
    /// Past [`AFTER_STEP_BODIES`] the settling bookkeeping of the rest of
    /// the bodies waits for a later step (each step starts at another
    /// body, so every one gets its turn); poses, falls and the cap are
    /// always seen to (nothing is frozen for lack of time).
    fn after_step(&mut self) {
        let mut scratch = std::mem::take(&mut self.after_step_scratch);
        scratch.clear();
        let AfterStepScratch {
            order,
            active,
            settled,
            damp,
            fallen,
            crossed,
        } = &mut scratch;
        let focus = havok_point(self.focus);
        order.extend(self.physics.active_bodies().map(|(h, _)| h));
        if !order.is_empty() {
            let start = (self.steps % order.len() as u64) as usize;
            order.rotate_left(start);
        }
        for (n, &h) in order.iter().enumerate() {
            let Some(b) = self.physics.bodies.get(h) else {
                continue;
            };
            if !b.is_dynamic() {
                continue;
            }
            let Ok(id) = u64::try_from(b.user_data) else {
                continue;
            };
            let Some(d) = self.bodies.get_mut(&id) else {
                continue;
            };
            if d.handle != h {
                continue;
            }
            let at = b.translation();
            if !at.is_finite() || at.z < d.placed.translation.z - to_havok(FALL_LIMIT) {
                fallen.push((id, h, *b.position()));
                continue;
            }
            if d.guarded {
                let com = b.center_of_mass();
                let was = d
                    .curr
                    .transform_point(b.mass_properties().local_mprops.local_com);
                // Downward only.
                if com.z < was.z {
                    crossed.push((h, was, com));
                }
            }
            d.prev = d.curr;
            d.curr = *b.position();
            self.dirty.insert(id);
            if d.seen + 1 < self.steps {
                d.woke = self.steps;
                // Woken touching something on its way: its rest, kept while
                // it slept, starts over, or it would be put straight back
                // to sleep over what is leaving it.
                if touches(&self.physics, b, |_, v| v >= SETTLE_REACH_SPEED) {
                    d.stir();
                }
            }
            d.seen = self.steps;
            if n >= self.after_step_bodies {
                let idle = d.resting() >= CAP_SLOW_STEPS;
                active.push(((at - focus).length_squared(), h, idle));
                continue;
            }
            let (linvel, angvel) = (b.linvel().length(), b.angvel().length());
            let slow = linvel < SETTLE_LINEAR && angvel < SETTLE_ANGULAR;
            d.slow_steps = if slow { d.slow_steps + 1 } else { 0 };
            // A jointed body settles by tight rules until it has been awake
            // a minute (see `JOINT_SETTLE_ANGULAR`).
            let tight = d.jointed && self.steps - d.woke < u64::from(JOINT_RESTLESS_STEPS);
            let stopped = linvel < SETTLE_LINEAR && angvel < JOINT_SETTLE_ANGULAR;
            d.joint_slow_steps = if stopped { d.joint_slow_steps + 1 } else { 0 };
            let quiet = linvel < SETTLE_LINEAR && angvel < JOINT_CALM_ANGULAR;
            d.calm_steps = if quiet { d.calm_steps + 1 } else { 0 };
            // Calmed once its swing is small, until it moves fast again.
            let calm =
                d.jointed && (d.calm_steps >= JOINT_CALM_STEPS || (d.calmed && d.slow_steps > 0));
            if calm != d.calmed {
                d.calmed = calm;
                damp.push((h, calm, d.damping));
            }
            let turn = if tight {
                JOINT_SETTLE_TURN
            } else {
                SETTLE_TURN
            };
            let moved = (d.curr.translation - d.anchor.translation).length();
            let turned = quat_of(&d.curr.rotation).angle_between(quat_of(&d.anchor.rotation));
            if moved < SETTLE_DISTANCE && turned < turn {
                d.still_steps += 1;
            } else {
                d.anchor = d.curr;
                d.still_steps = 0;
            }
            if (d.curr.translation - d.place).length() < SETTLE_REACH {
                d.place_steps += 1;
            } else {
                d.place = d.curr.translation;
                d.place_steps = 0;
            }
            // Settled by place, or slow for a long while: a slow slide (an
            // item creeping down a slope near its friction angle) goes on.
            let settles = if tight {
                d.still_steps >= SETTLE_STEPS || d.joint_slow_steps >= JOINT_SLOW_STEPS
            } else {
                d.still_steps >= SETTLE_STEPS
                    || d.slow_steps >= SLOW_SETTLE_STEPS
                    || (!d.jointed
                        && d.place_steps >= SLOW_SETTLE_STEPS
                        && linvel < SETTLE_REACH_SPEED)
            };
            if settles {
                settled.push(h);
                continue;
            }
            let idle = d.resting() >= CAP_SLOW_STEPS;
            active.push(((at - focus).length_squared(), h, idle));
        }
        for &(h, calm, (linear, angular)) in damp.iter() {
            if let Some(b) = self.physics.bodies.get_mut(h) {
                let least = if calm { JOINT_CALM_DAMPING } else { 0.0 };
                b.set_linear_damping(linear.max(least));
                b.set_angular_damping(angular.max(least));
            }
        }
        // What the solver pushed through the ground (a thin item with
        // others landing on it) goes back on top of it.
        for &(h, was, com) in crossed.iter() {
            let (from, to) = (game_point(was), game_point(com));
            let Some((_, hit)) = self.cast_fixed(from, to - from, from.distance(to)) else {
                continue;
            };
            // A floor, not the side of something it brushed past.
            if hit.normal.z < 0.7 {
                continue;
            }
            let on =
                havok_point(from + (to - from).normalize_or_zero() * to_game(hit.time_of_impact))
                    + hit.normal * to_havok(RECOVER_LIFT);
            if let Some(b) = self.physics.bodies.get_mut(h) {
                let p = *b.position();
                b.set_position(
                    Pose::from_parts(p.translation + (on - com), p.rotation),
                    true,
                );
                b.set_linvel(Vector::ZERO, true);
                if let Some(d) = u64::try_from(b.user_data)
                    .ok()
                    .and_then(|id| self.bodies.get_mut(&id))
                {
                    d.prev = *b.position();
                    d.curr = *b.position();
                }
            }
        }
        let mut hanging = HashMap::new();
        for &h in settled.iter() {
            if self.hangs(h, &mut hanging) {
                continue;
            }
            if let Some(b) = self.physics.bodies.get_mut(h) {
                b.sleep();
            }
        }
        for &(id, h, at) in fallen.iter() {
            // Past the limit with ground below it is a long fall, not a
            // body through the world: it goes on and lands.
            if at.translation.is_finite() && self.ground_under(h, at.translation) {
                if let Some(d) = self.bodies.get_mut(&id) {
                    d.prev = d.curr;
                    d.curr = at;
                    self.dirty.insert(id);
                }
                continue;
            }
            self.put_back(instance_of(id));
        }
        let mut awake = active.len();
        self.peak_active = self.peak_active.max(awake);
        if awake > self.max_active {
            // The slow ones farthest from the focus sleep; a moving body
            // is never frozen.
            active.retain(|a| a.2);
            active.sort_by(|a, b| b.0.total_cmp(&a.0));
            for &(_, h, _) in active.iter() {
                if awake <= self.max_active {
                    break;
                }
                // One that would hang takes none of the places.
                if self.hangs(h, &mut hanging) {
                    continue;
                }
                if let Some(b) = self.physics.bodies.get_mut(h) {
                    b.sleep();
                    awake -= 1;
                }
            }
        }
        self.active_now = awake;
        self.after_step_scratch = scratch;
    }

    /// Whether the body `h` would hang where it is, asleep: it has gravity
    /// and no joint, and nothing without them (something fixed) holds it,
    /// itself or through bodies slower than [`SETTLE_REACH_SPEED`]. `known`
    /// has this step's answers: a heap is walked once, not for each body.
    fn hangs(&self, h: RigidBodyHandle, known: &mut HashMap<RigidBodyHandle, bool>) -> bool {
        if let Some(&hangs) = known.get(&h) {
            return hangs;
        }
        known.insert(h, true);
        let (mut group, mut next, mut held) = (vec![h], 0, false);
        while let Some(b) = group.get(next).filter(|_| !held) {
            next += 1;
            held = self.physics.bodies.get(*b).is_none_or(|b| {
                let d = u64::try_from(b.user_data).ok();
                let d = d.and_then(|id| self.bodies.get(&id));
                let falls = b.is_dynamic() && b.gravity_scale() != 0.0;
                !falls
                    || d.is_some_and(|d| d.jointed)
                    || touches(&self.physics, b, |other, v| {
                        let Some(o) = other.filter(|_| v < SETTLE_REACH_SPEED) else {
                            return v < SETTLE_REACH_SPEED;
                        };
                        let hangs = *known.entry(o).or_insert_with(|| {
                            group.push(o);
                            true
                        });
                        !hangs
                    })
            });
        }
        if held {
            // What `h` touches is not held through it if it is on its way.
            let b = self.physics.bodies.get(h);
            let slow = b.is_some_and(|b| b.linvel().length() < SETTLE_REACH_SPEED);
            for o in group {
                if slow || o == h {
                    known.insert(o, false);
                } else {
                    known.remove(&o);
                }
            }
        }
        !held
    }

    /// Puts every body of the instance `key` back where it was placed,
    /// fixed again: it can be pushed anew, and the contacts of the pose it
    /// was placed in do not wake it.
    fn put_back(&mut self, key: u64) {
        let Some(e) = self.by_key.get(&key).and_then(|&i| self.entries.get(i)) else {
            return;
        };
        for (part, &h) in e.bodies.iter().enumerate() {
            let id = draw_id(key, part as u64);
            let Some(d) = self.bodies.get_mut(&id) else {
                continue;
            };
            d.prev = d.placed;
            d.curr = d.placed;
            d.anchor = d.placed;
            d.slow_steps = 0;
            d.still_steps = 0;
            d.place = d.placed.translation;
            d.place_steps = 0;
            d.joint_slow_steps = 0;
            d.calm_steps = 0;
            d.calmed = false;
            if let Some(b) = self.physics.bodies.get_mut(h) {
                b.set_linear_damping(d.damping.0);
                b.set_angular_damping(d.damping.1);
                b.set_linvel(Vector::ZERO, false);
                b.set_angvel(Vector::ZERO, false);
                b.set_body_type(RigidBodyType::Fixed, false);
                b.set_position(d.placed, false);
            }
            self.dirty.insert(id);
        }
    }

    /// Whether anything solid is below `from`, other than the body `h`.
    fn ground_under(&self, h: RigidBodyHandle, from: Vector) -> bool {
        let filter = QueryFilter::default()
            .exclude_sensors()
            .exclude_rigid_body(h)
            .predicate(&is_enabled);
        let ray = Ray::new(from, Vector::new(0.0, 0.0, -1.0));
        self.physics
            .query_pipeline_with_filter(filter)
            .cast_ray(&ray, GROUND_SEARCH, true)
            .is_some()
    }

    /// Instances that became simulated bodies since the last call.
    pub fn take_promoted(&mut self) -> Vec<Promoted> {
        std::mem::take(&mut self.promoted)
    }

    /// The poses of the simulated bodies that are awake, or fell asleep
    /// since the last call, drawn `alpha` (0..1) of the way from the
    /// previous step to the last one; and the fixed rest of each jointed
    /// instance that became simulated since (asleep, where it was placed).
    pub fn take_pose_updates(&mut self, alpha: f32) -> Vec<PoseUpdate> {
        let alpha = alpha.clamp(0.0, 1.0);
        let mut out = std::mem::take(&mut self.rests);
        let mut settled = Vec::new();
        for &id in &self.dirty {
            let Some(d) = self.bodies.get(&id) else {
                settled.push(id);
                continue;
            };
            let asleep = self
                .physics
                .bodies
                .get(d.handle)
                .is_none_or(|b| b.is_sleeping() || !b.is_dynamic());
            // A body that fell asleep is drawn exactly where it rests.
            let a = if asleep { 1.0 } else { alpha };
            out.push(PoseUpdate {
                key: d.key,
                draw: id,
                model: Arc::clone(&d.drawn_model),
                transform: drawn(&d.prev, &d.curr, a, d.scale),
                position: game_point(d.curr.translation),
                rotation: quat_of(&d.curr.rotation),
                asleep,
            });
            if asleep {
                settled.push(id);
            }
        }
        for k in settled {
            self.dirty.remove(&k);
        }
        out.sort_by_key(|u| u.draw);
        out
    }

    /// Whether the body drawn by `draw` ([`PoseUpdate::draw`]) is at
    /// rest: fixed or asleep. What has no body counts as at rest.
    pub fn is_asleep(&self, draw: u64) -> bool {
        self.bodies
            .get(&draw)
            .and_then(|d| self.physics.bodies.get(d.handle))
            .is_none_or(|b| b.is_sleeping() || !b.is_dynamic())
    }

    /// Activates the body drawn by `draw` ([`PoseUpdate::draw`]; a
    /// reference's key for its first body) and sets its velocity to
    /// `velocity` (game units per second): a hit, a gust. Returns whether
    /// there is such a body.
    pub fn kick(&mut self, draw: u64, velocity: Vec3) -> bool {
        let Some(h) = self.bodies.get(&draw).map(|d| d.handle) else {
            return false;
        };
        self.activate_handle(h);
        self.stir(h);
        let v = havok_point(velocity);
        match self.physics.bodies.get_mut(h) {
            Some(b) if b.is_dynamic() && v.is_finite() => {
                b.set_linvel(v, true);
                true
            }
            _ => false,
        }
    }

    /// Makes the placed body of reference `key` dynamic (and awake), so it
    /// falls and reacts from now on; every body of a jointed instance
    /// together. Returns whether there is such a body.
    pub fn activate(&mut self, key: u64) -> bool {
        match self.bodies.get(&key).map(|d| d.handle) {
            Some(h) => {
                self.activate_handle(h);
                true
            }
            None => false,
        }
    }

    /// Lets the instance `key` fall: [`CollisionWorld::activate`], now or,
    /// while its shapes are still being built, as soon as it is in. For
    /// what is put into the world in the air (a dropped item).
    pub fn release(&mut self, key: u64) {
        let Some(e) = self.by_key.get(&key).and_then(|&i| self.entries.get_mut(i)) else {
            return;
        };
        if e.state == EntryState::Waiting {
            e.release = true;
        } else {
            self.fall(key);
        }
    }

    /// [`CollisionWorld::activate`] with the guard of a released instance.
    fn fall(&mut self, key: u64) {
        self.activate(key);
        for part in 0..REST_PART {
            let Some(d) = self.bodies.get_mut(&draw_id(key, part)) else {
                break;
            };
            d.guarded = true;
        }
    }

    /// [`CollisionWorld::activate`] for every placed body, spread over the
    /// next steps ([`ACTIVATIONS_PER_STEP`] a step, nearest the focus
    /// first) so that a whole room knocked loose does not land on one
    /// step.
    pub fn activate_all(&mut self) {
        let focus = havok_point(self.focus);
        // By distance, then key: the result does not depend on the hash
        // map.
        let mut keyed: Vec<(f32, u64, RigidBodyHandle)> = self
            .bodies
            .iter()
            .map(|(&k, d)| ((d.placed.translation - focus).length_squared(), k, d.handle))
            .collect();
        keyed.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        self.activations = keyed.into_iter().map(|(_, _, h)| h).collect();
    }

    fn activate_handle(&mut self, h: RigidBodyHandle) {
        let Some(b) = self.physics.bodies.get(h) else {
            return;
        };
        if !b.is_fixed() {
            return;
        }
        // Only a placed body ever becomes dynamic: the landscape and the
        // static instances are fixed for good.
        let Some(key) = u64::try_from(b.user_data)
            .ok()
            .and_then(|id| self.bodies.get(&id).filter(|d| d.handle == h))
            .map(|d| d.key)
        else {
            return;
        };
        let Some(e) = self.by_key.get(&key).and_then(|&i| self.entries.get(i)) else {
            return;
        };
        let (handles, rest) = (e.bodies.clone(), e.rest.clone());
        let mut announce = false;
        for (part, h) in handles.into_iter().enumerate() {
            if let Some(b) = self.physics.bodies.get_mut(h) {
                b.set_body_type(RigidBodyType::Dynamic, true);
            }
            let id = draw_id(key, part as u64);
            if let Some(d) = self.bodies.get_mut(&id) {
                announce |= !d.announced;
                d.announced = true;
            }
            self.dirty.insert(id);
        }
        let Some(d) = self.bodies.get(&key) else {
            return;
        };
        if announce {
            self.promoted.push(Promoted {
                key,
                model: Arc::clone(&d.model),
                original: d.original,
            });
            if let Some(rest) = rest {
                let (_, r, t) = d.original.to_scale_rotation_translation();
                self.rests.push(PoseUpdate {
                    key,
                    draw: draw_id(key, REST_PART),
                    model: rest,
                    transform: d.original,
                    position: t,
                    rotation: r,
                    asleep: true,
                });
            }
        }
    }

    /// Pushes the simulated body that owns `collider` the way a character
    /// walking into it would: `direction` (unit, Havok axes) is where the
    /// character moves into it at `speed` (Havok units per second); the
    /// body gains speed along it up to `speed`, by the reduced mass of the
    /// two. The push acts at `at` (Havok units, world), where the
    /// character touches the body, so a push off the centre of mass turns
    /// the body too; `None` pushes through the centre of mass. Does
    /// nothing for fixed colliders.
    pub fn push(
        &mut self,
        collider: ColliderHandle,
        direction: Vector,
        speed: f32,
        pusher_mass: f32,
        at: Option<Vector>,
    ) {
        let Some(parent) = self
            .physics
            .colliders
            .get(collider)
            .and_then(|c| c.parent())
        else {
            return;
        };
        if !(speed.is_finite() && speed > 0.0) {
            return;
        }
        self.activate_handle(parent);
        let Some(b) = self.physics.bodies.get_mut(parent) else {
            return;
        };
        if !b.is_dynamic() {
            return;
        }
        let dir = direction.normalize_or_zero();
        let gain = (speed - b.linvel().dot(dir)).max(0.0);
        let m = b.mass();
        let reduced = m * pusher_mass / (m + pusher_mass).max(f32::EPSILON);
        let impulse = dir * gain * reduced;
        match at.filter(|p| p.is_finite()) {
            Some(p) => b.apply_impulse_at_point(impulse, p, true),
            None => b.apply_impulse(impulse, true),
        }
    }

    /// Reports which trigger volumes the shape `shape` (Havok units,
    /// centred at `centre`, game units) overlaps for `occupant`; entering
    /// or leaving one queues a [`TriggerEvent`].
    pub fn sense(&mut self, occupant: u64, shape: &SharedShape, centre: Vec3) {
        let pose = Pose::from_translation(havok_point(centre));
        let filter = QueryFilter::from(QueryFilterFlags::EXCLUDE_SOLIDS).predicate(&is_enabled);
        let now: HashSet<u64> = self
            .physics
            .intersect_shape(pose, &**shape, filter)
            .filter_map(|(_, c)| u64::try_from(c.user_data).ok())
            .collect();
        // No entry for one inside nothing: every instance removed looks
        // through them.
        let before = self.inside.remove(&occupant).unwrap_or_default();
        let mut entered: Vec<u64> = now.difference(&before).copied().collect();
        let mut left: Vec<u64> = before.difference(&now).copied().collect();
        if !now.is_empty() {
            self.inside.insert(occupant, now);
        }
        entered.sort_unstable();
        left.sort_unstable();
        self.events
            .extend(entered.into_iter().map(|trigger| TriggerEvent {
                trigger,
                occupant,
                entered: true,
            }));
        self.events
            .extend(left.into_iter().map(|trigger| TriggerEvent {
                trigger,
                occupant,
                entered: false,
            }));
    }

    /// [`CollisionWorld::sense`] for a capsule standing at `feet` (game
    /// units): an actor that has none in the collision world, or whose own
    /// takes no part in triggers. Only the volumes near it are looked at.
    pub fn sense_capsule(&mut self, occupant: u64, feet: Vec3, radius: f32, height: f32) {
        let (shape, _) = capsule(feet, radius, height);
        self.sense(occupant, &shape, feet + Vec3::Z * (height * 0.5));
    }

    /// Who is inside a trigger volume now.
    pub fn occupants(&self) -> impl Iterator<Item = u64> + '_ {
        self.inside.keys().copied()
    }

    /// Forgets who is inside what, and the events not taken, telling
    /// nothing: they belong to a game left behind by a load.
    pub fn forget_occupants(&mut self) {
        self.inside.clear();
        self.events.clear();
    }

    /// `occupant` leaves every trigger it is inside (it stopped being
    /// sensed: the free camera, say), as [`TriggerEvent`]s.
    pub fn leave_all(&mut self, occupant: u64) {
        let Some(inside) = self.inside.remove(&occupant) else {
            return;
        };
        let mut left: Vec<u64> = inside.into_iter().collect();
        left.sort_unstable();
        self.events
            .extend(left.into_iter().map(|trigger| TriggerEvent {
                trigger,
                occupant,
                entered: false,
            }));
    }

    /// The trigger events since the last call, in the order they happened.
    pub fn take_trigger_events(&mut self) -> Vec<TriggerEvent> {
        std::mem::take(&mut self.events)
    }

    /// Where the ray `origin + t * dir` first crosses the solid collision
    /// of the instance `key` within `max` units, for picking what the
    /// crosshair is on (a door's collision counts while it is open: the
    /// door can still be closed). `None` when the instance has no solid
    /// collision in the world (a marker, a trigger, shapes still being
    /// built, unknown key): the caller falls back to something else.
    /// `Some(None)` is a miss.
    pub fn ray_hit(&self, key: u64, origin: Vec3, dir: Vec3, max: f32) -> Option<Option<f32>> {
        // A corpse is where its ragdoll lies.
        if let Some(hit) = self.ragdoll_ray(key, origin, dir, max) {
            return Some(hit);
        }
        let e = self.entries.get(*self.by_key.get(&key)?)?;
        if e.state != EntryState::Inserted {
            return None;
        }
        let dir = dir.try_normalize()?;
        let ray = Ray::new(havok_point(origin), Vector::new(dir.x, dir.y, dir.z));
        let max = to_havok(max);
        let mut handles = e
            .handles
            .iter()
            .copied()
            .chain(e.body_colliders.iter().copied())
            .peekable();
        handles.peek()?;
        let nearest = handles
            .filter_map(|h| self.physics.colliders.get(h))
            .filter_map(|c| c.shape().cast_ray(c.position(), &ray, max, true))
            .min_by(f32::total_cmp);
        Some(nearest.map(to_game))
    }

    /// The point of the instance `key`'s solid collision nearest `to`
    /// (game units); `to` itself from inside it. `None` as
    /// [`CollisionWorld::ray_hit`] answers it.
    pub fn nearest_point(&self, key: u64, to: Vec3) -> Option<Vec3> {
        let e = self.entries.get(*self.by_key.get(&key)?)?;
        if e.state != EntryState::Inserted {
            return None;
        }
        let at = havok_point(to);
        e.handles
            .iter()
            .chain(&e.body_colliders)
            .filter_map(|&h| self.physics.colliders.get(h))
            .map(|c| c.shape().project_point(c.position(), at, true).point)
            .map(game_point)
            .min_by(|a, b| a.distance(to).total_cmp(&b.distance(to)))
    }

    /// The scene queries for the world itself: sensors, disabled colliders
    /// and character capsules excluded (the ground under a character is
    /// never another character).
    pub fn queries(&self) -> QueryPipeline<'_> {
        self.physics.query_pipeline_with_filter(
            QueryFilter::default()
                .exclude_sensors()
                .predicate(&is_solid_world),
        )
    }

    /// Whether a character of `radius` and `height` can be put with its
    /// feet at `feet` (game units) without being inside anything solid or
    /// another character's capsule. The lowest `step` over the feet is not
    /// looked at: the ground there may rise. The capsule of `me` does not
    /// count.
    pub fn has_room(
        &self,
        feet: Vec3,
        radius: f32,
        height: f32,
        step: f32,
        me: Option<u64>,
    ) -> bool {
        let (shape, pose) = capsule(feet + Vec3::Z * step, radius, height - step);
        let queries = self.character_queries(me);
        queries.intersect_shape(pose, &*shape).next().is_none()
    }

    /// The scene queries for moving the character `me`: the world and the
    /// other characters' capsules (sensors, disabled colliders and `me`'s
    /// own capsule excluded). An actor's (`me` is not the player) also
    /// pass the leaves of an open door
    /// ([`CollisionWorld::set_door`]).
    pub fn character_queries(&self, me: Option<u64>) -> QueryPipeline<'_> {
        let mut filter = QueryFilter::default()
            .exclude_sensors()
            .predicate(&is_enabled);
        if let Some(own) = me.and_then(|k| self.actors.get(&k)) {
            filter = filter.exclude_collider(own.handle);
        }
        if me != Some(PLAYER) {
            filter = filter.predicate(&is_in_an_actors_way);
        }
        self.physics.query_pipeline_with_filter(filter)
    }

    /// [`CollisionWorld::character_queries`] for an actor squeezing past
    /// others: the world and the player's capsule only.
    pub fn squeeze_queries(&self) -> QueryPipeline<'_> {
        self.physics.query_pipeline_with_filter(
            QueryFilter::default()
                .exclude_sensors()
                .predicate(&is_world_or_player),
        )
    }

    /// Places the capsule of the character `key` (an actor, the player)
    /// with its feet at `feet` (game units): other characters do not walk
    /// through it ([`CollisionWorld::character_queries`]). Adds it, or
    /// moves and resizes the one there. The capsule takes no part in the
    /// simulation: clutter and triggers ignore it, and so do
    /// [`CollisionWorld::queries`].
    pub fn set_actor(&mut self, key: u64, feet: Vec3, radius: f32, height: f32) {
        let old = self.actors.remove(&key);
        let rig = old.as_ref().and_then(|a| a.rig.clone());
        let hull = old.as_ref().and_then(|a| a.hull.clone());
        let handle = match &old {
            Some(a) if a.radius == radius && a.height == height => {
                let (_, pose) = actor_shape(feet, radius, height, hull.as_ref());
                if let Some(c) = self.physics.colliders.get_mut(a.handle) {
                    c.set_position(pose);
                }
                a.handle
            }
            other => {
                if let Some(old) = other.as_ref().map(|a| a.handle) {
                    self.physics.remove_collider(old);
                }
                self.insert_actor(key, actor_shape(feet, radius, height, hull.as_ref()))
            }
        };
        self.refresh_aabb(handle);
        self.actors.insert(
            key,
            ActorCapsule {
                handle,
                feet,
                radius,
                height,
                hull,
                rig,
            },
        );
    }

    fn insert_actor(&mut self, key: u64, (shape, pose): (SharedShape, Pose)) -> ColliderHandle {
        let c = ColliderBuilder::new(shape)
            .position(pose)
            // Nothing in the simulation touches it: only the characters'
            // queries find it.
            .collision_groups(InteractionGroups::none())
            .user_data(ACTOR_TAG | u128::from(key))
            .build();
        self.physics.insert_collider(c, None)
    }

    /// Gives the actor `key` the hull others meet in place of its upright
    /// capsule (`None`: the capsule again), turned to `yaw`. Nothing
    /// without a capsule.
    pub fn set_actor_hull(&mut self, key: u64, hull: Option<Arc<Hull>>, yaw: f32) {
        let Some(a) = self.actors.get(&key) else {
            return;
        };
        let (old, feet, radius, height) = (a.handle, a.feet, a.radius, a.height);
        if hull.is_none() && a.hull.is_none() {
            return;
        }
        let yaw = if yaw.is_finite() { yaw } else { 0.0 };
        let hull = hull.map(|h| (h, yaw));
        self.physics.remove_collider(old);
        let handle = self.insert_actor(key, actor_shape(feet, radius, height, hull.as_ref()));
        self.refresh_aabb(handle);
        if let Some(a) = self.actors.get_mut(&key) {
            a.handle = handle;
            a.hull = hull;
        }
    }

    /// Turns the hull of `key`, if it has one, to `yaw`.
    pub fn turn_actor(&mut self, key: u64, yaw: f32) {
        let Some(a) = self.actors.get_mut(&key) else {
            return;
        };
        let (handle, feet) = (a.handle, a.feet);
        match a.hull.as_mut() {
            Some((_, old)) if yaw.is_finite() && *old != yaw => *old = yaw,
            _ => return,
        }
        if let Some(c) = self.physics.colliders.get_mut(handle) {
            c.set_position(hull_pose(feet, yaw));
        }
        self.refresh_aabb(handle);
    }

    /// The hull of `key`, if it has one.
    pub fn actor_hull(&self, key: u64) -> Option<&Arc<Hull>> {
        self.actors.get(&key)?.hull.as_ref().map(|h| &h.0)
    }

    /// Moves the capsule of `key` to `feet`; false (nothing done) when it
    /// has none.
    pub fn move_actor(&mut self, key: u64, feet: Vec3) -> bool {
        let Some(a) = self.actors.get_mut(&key) else {
            return false;
        };
        if a.feet == feet {
            return true;
        }
        a.feet = feet;
        let pose = match &a.hull {
            Some((_, yaw)) => hull_pose(feet, *yaw),
            None => capsule(feet, a.radius, a.height).1,
        };
        let handle = a.handle;
        if let Some(c) = self.physics.colliders.get_mut(handle) {
            c.set_position(pose);
        }
        self.refresh_aabb(handle);
        true
    }

    /// The water plane `key` (the one the renderer draws under that
    /// key) from `min` to `max` at `height`. One that is not finite is
    /// none.
    pub fn set_water(&mut self, key: u64, min: Vec2, max: Vec2, height: f32) {
        if min.is_finite() && max.is_finite() && height.is_finite() {
            self.water.insert(key, (min, max, height));
        } else {
            self.water.remove(&key);
        }
    }

    pub fn remove_water(&mut self, key: u64) {
        self.water.remove(&key);
    }

    /// The height of the water's surface at `at` (x, y), if a water
    /// plane covers it: the one rule for where water is, as the eye
    /// under it has ([`CollisionWorld::set_water`]). A few dozen planes
    /// at most are loaded.
    pub fn water_surface(&self, at: Vec3) -> Option<f32> {
        self.water
            .values()
            .filter(|(min, max, _)| {
                at.x >= min.x && at.x <= max.x && at.y >= min.y && at.y <= max.y
            })
            .map(|w| w.2)
            .reduce(f32::max)
    }

    /// Takes out the capsule of `key` (the actor left, died, or the player
    /// took the free camera).
    pub fn remove_actor(&mut self, key: u64) {
        if let Some(a) = self.actors.remove(&key) {
            self.physics.remove_collider(a.handle);
        }
    }

    /// Where the capsule of `key` stands, if it has one.
    pub fn actor_feet(&self, key: u64) -> Option<Vec3> {
        self.actors.get(&key).map(|a| a.feet)
    }

    /// The radius (game units) of the capsule of `key`, if it has one.
    pub fn actor_radius(&self, key: u64) -> Option<f32> {
        self.actors.get(&key).map(|a| a.radius)
    }

    /// Puts a moved collider's bounds in the broad phase at once, so the
    /// queries of this same step see it where it is (the step would only
    /// do it on its next update).
    fn refresh_aabb(&mut self, handle: ColliderHandle) {
        let Some(aabb) = self
            .physics
            .colliders
            .get(handle)
            .map(Collider::compute_aabb)
        else {
            return;
        };
        let params = self.physics.integration_parameters;
        self.physics.broad_phase.set_aabb(&params, handle, aabb);
    }

    /// Whether a character's capsule with its feet at `feet` would overlap
    /// the solid world or another character's capsule (`me`'s own is left
    /// out): a place no one can be put.
    pub fn capsule_blocked(&self, feet: Vec3, radius: f32, height: f32, me: Option<u64>) -> bool {
        let (shape, pose) = capsule(feet, radius, height);
        self.character_queries(me)
            .intersect_shape(pose, &*shape)
            .next()
            .is_some()
    }

    /// [`CollisionWorld::capsule_blocked`] for one who gets up there:
    /// what is simulated (its own ragdoll, another's, loose clutter) does
    /// not count, as the capsule pushes it aside.
    pub fn standing_blocked(&self, feet: Vec3, radius: f32, height: f32, me: Option<u64>) -> bool {
        let (shape, pose) = capsule(feet, radius, height);
        let mut filter = QueryFilter::exclude_dynamic()
            .exclude_sensors()
            .predicate(&is_enabled);
        if let Some(own) = me.and_then(|k| self.actors.get(&k)) {
            filter = filter.exclude_collider(own.handle);
        }
        let queries = self.physics.query_pipeline_with_filter(filter);
        queries.intersect_shape(pose, &*shape).next().is_some()
    }

    /// How far along the ray from `origin` toward `dir` what does not
    /// move is first met within `max` units (characters, sensors and
    /// every simulated body passed through), leaving any solid shape
    /// `origin` is in: the way a body lying there has to a spot.
    pub fn fixed_ray_out(&self, origin: Vec3, dir: Vec3, max: f32) -> Option<f32> {
        let dir = dir.try_normalize()?;
        let ray = Ray::new(havok_point(origin), Vector::new(dir.x, dir.y, dir.z));
        let at = havok_point(origin);
        let outside = |h: ColliderHandle, c: &Collider| {
            is_solid_world(h, c) && !c.shape().contains_point(c.position(), at)
        };
        let queries = self.physics.query_pipeline_with_filter(
            QueryFilter::exclude_dynamic()
                .exclude_sensors()
                .predicate(&outside),
        );
        let (_, toi) = queries.cast_ray(&ray, to_havok(max), true)?;
        Some(to_game(toi))
    }

    /// How far along the ray `origin + t * dir` the solid world is first
    /// met within `max` units (characters, sensors and disabled colliders
    /// excluded): what stops an arrow.
    pub fn world_ray(&self, origin: Vec3, dir: Vec3, max: f32) -> Option<f32> {
        let dir = dir.try_normalize()?;
        let ray = Ray::new(havok_point(origin), Vector::new(dir.x, dir.y, dir.z));
        let (_, toi) = self.queries().cast_ray(&ray, to_havok(max), true)?;
        Some(to_game(toi))
    }

    /// [`CollisionWorld::world_ray`] for what an object sends out from
    /// `origin`: it passes through the instance `key` (a dart leaves from
    /// inside its own port) and out of any solid shape `origin` is in (the
    /// wall a flame statue is set into).
    pub fn world_ray_past(&self, key: u64, origin: Vec3, dir: Vec3, max: f32) -> Option<f32> {
        let dir = dir.try_normalize()?;
        let ray = Ray::new(havok_point(origin), Vector::new(dir.x, dir.y, dir.z));
        let at = havok_point(origin);
        let others = |h: ColliderHandle, c: &Collider| {
            is_solid_world(h, c)
                && c.user_data != u128::from(key)
                && !c.shape().contains_point(c.position(), at)
        };
        let queries = self.physics.query_pipeline_with_filter(
            QueryFilter::default().exclude_sensors().predicate(&others),
        );
        let (_, toi) = queries.cast_ray(&ray, to_havok(max), true)?;
        Some(to_game(toi))
    }

    /// [`CollisionWorld::world_ray`] for a camera: the simulated bodies
    /// (clutter: a bowl, a broom, a chair that can be pushed; a corpse) do
    /// not stop it, only what never moves (the landscape, walls, fixed props).
    pub fn camera_ray(&self, origin: Vec3, dir: Vec3, max: f32) -> Option<f32> {
        Some(to_game(self.cast_fixed(origin, dir, max)?.1.time_of_impact))
    }

    /// [`CollisionWorld::camera_ray`], also saying what it met: what stays
    /// where it is, so what is left on it stays on it. `None` too for a
    /// collider of no landscape cell and no instance.
    pub fn fixed_hit(&self, origin: Vec3, dir: Vec3, max: f32) -> Option<FixedHit> {
        let (handle, hit) = self.cast_fixed(origin, dir, max)?;
        let instance = match self.surface_of(handle)? {
            HitSurface::Terrain(_) => None,
            HitSurface::Instance { key, model } => {
                Some((model, self.entries.get(*self.by_key.get(&key)?)?.xf))
            }
        };
        let n = hit.normal;
        Some(FixedHit {
            distance: to_game(hit.time_of_impact),
            normal: Vec3::new(n.x, n.y, n.z),
            instance,
        })
    }

    /// The first collider of what never moves along the ray.
    fn cast_fixed(
        &self,
        origin: Vec3,
        dir: Vec3,
        max: f32,
    ) -> Option<(ColliderHandle, rapier3d::parry::query::RayIntersection)> {
        let dir = dir.try_normalize()?;
        let ray = Ray::new(havok_point(origin), Vector::new(dir.x, dir.y, dir.z));
        let is_fixed = |_: ColliderHandle, c: &Collider| {
            c.is_enabled()
                && !is_actor(c)
                && !c
                    .parent()
                    .and_then(|h| self.physics.bodies.get(h).map(|b| (h, b)))
                    .and_then(|(h, b)| Some((h, u64::try_from(b.user_data).ok()?)))
                    .is_some_and(|(h, id)| self.bodies.get(&id).is_some_and(|d| d.handle == h))
        };
        // The dynamic ones left are ragdolls: a corpse stops no camera.
        let queries = self.physics.query_pipeline_with_filter(
            QueryFilter::exclude_dynamic()
                .exclude_sensors()
                .predicate(&is_fixed),
        );
        queries.cast_ray_and_get_normal(&ray, to_havok(max), true)
    }

    /// Height (game units) of the first surface straight below `from`
    /// within `max` units; `None` when nothing is there.
    pub fn ground_below(&self, from: Vec3, max: f32) -> Option<f32> {
        let ray = Ray::new(havok_point(from), Vector::new(0.0, 0.0, -1.0));
        let (_, toi) = self.queries().cast_ray(&ray, to_havok(max), true)?;
        Some(from.z - to_game(toi))
    }

    /// [`CollisionWorld::ground_below`] on what does not move only: a loose
    /// thing lying about (a plate, a leek) is not the ground.
    pub fn fixed_ground_below(&self, from: Vec3, max: f32) -> Option<f32> {
        let ray = Ray::new(havok_point(from), Vector::new(0.0, 0.0, -1.0));
        let queries = self.physics.query_pipeline_with_filter(
            QueryFilter::exclude_dynamic()
                .exclude_sensors()
                .predicate(&is_solid_world),
        );
        let (_, toi) = queries.cast_ray(&ray, to_havok(max), true)?;
        Some(from.z - to_game(toi))
    }

    /// Like [`CollisionWorld::ground_below`], also saying what was hit.
    pub fn ground_hit_below(&self, from: Vec3, max: f32) -> Option<GroundHit> {
        let ray = Ray::new(havok_point(from), Vector::new(0.0, 0.0, -1.0));
        let (handle, hit) = self
            .queries()
            .cast_ray_and_get_normal(&ray, to_havok(max), true)?;
        Some(GroundHit {
            z: from.z - to_game(hit.time_of_impact),
            surface: self.surface_of(handle)?,
            material: self.material_of(handle, hit.subshape),
        })
    }

    /// The Havok material of the part `subshape` (a triangle of the mesh,
    /// a child of the compound) of a placed instance's fixed collider or
    /// simulated body.
    fn material_of(&self, handle: ColliderHandle, subshape: u32) -> Option<u32> {
        let c = self.physics.colliders.get(handle)?;
        if c.user_data & (TERRAIN_TAG | ACTOR_TAG) != 0 {
            return None;
        }
        // A body after the first carries its part's id, not the instance's.
        let key = instance_of(u64::try_from(c.user_data).ok()?);
        let e = self.entries.get(*self.by_key.get(&key)?)?;
        let Some(ModelState::Ready(shapes)) = self.models.get(&e.mk) else {
            return None;
        };
        // A simulated body's pieces.
        if let Some(body) = c.parent() {
            let part = e.bodies.iter().position(|h| *h == body)?;
            // Those without a mass got no body.
            let mut inserted =
                (shapes.bodies.iter()).filter(|b| body_mass(&b.shape, b.mass).is_some());
            let materials = &inserted.nth(part)?.materials;
            let m = match materials.len() {
                1 => materials[0],
                _ => *materials.get(subshape as usize)?,
            };
            return (m != 0).then_some(m);
        }
        let at = e.handles.iter().position(|h| *h == handle)?;
        // Past the fixed colliders come the ones that can move.
        let moving = at.checked_sub(shapes.shapes().count());
        if let Some(moving) = moving {
            if let Some(k) = shapes.keyed.get(moving) {
                return Some(k.1).filter(|&m| m != 0);
            }
            // Then a static's would-be bodies.
            let materials = &shapes.bodies.get(moving - shapes.keyed.len())?.materials;
            let m = match materials.len() {
                1 => materials[0],
                _ => *materials.get(subshape as usize)?,
            };
            return (m != 0).then_some(m);
        }
        // The fixed colliders are the mesh, then the primitives.
        let mesh = at == 0 && shapes.mesh.is_some();
        let list = if mesh {
            &shapes.mesh_materials
        } else {
            &shapes.convex_materials
        };
        let m = match list.len() {
            0 => return None,
            1 => list[0],
            _ => *list.get(subshape as usize)?,
        };
        (m != 0).then_some(m)
    }

    /// The landscape cell or placed instance a collider belongs to.
    /// Colliders carry their owner in `user_data`: a landscape cell's key
    /// tagged with [`TERRAIN_TAG`], or an instance's key.
    fn surface_of(&self, handle: ColliderHandle) -> Option<HitSurface> {
        let data = self.physics.colliders.get(handle)?.user_data;
        if data & TERRAIN_TAG != 0 {
            return Some(HitSurface::Terrain(
                u64::try_from(data & !TERRAIN_TAG).ok()?,
            ));
        }
        let key = u64::try_from(data).ok()?;
        let e = self.entries.get(*self.by_key.get(&key)?)?;
        Some(HitSurface::Instance {
            key,
            model: Arc::clone(&e.model),
        })
    }

    pub fn stats(&self) -> WorldStats {
        let mut times: Vec<Duration> = self.step_times.iter().copied().collect();
        times.sort_unstable();
        let pct = |p: f32| {
            times
                .get(((times.len() as f32 - 1.0) * p).round() as usize)
                .copied()
                .unwrap_or_default()
        };
        let (mut ready, mut pending, mut failed) = (0, 0, 0);
        for s in self.models.values() {
            match s {
                ModelState::Ready(_) => ready += 1,
                ModelState::Pending => pending += 1,
                ModelState::Failed => failed += 1,
            }
        }
        WorldStats {
            instances: self.entries.len(),
            waiting: self
                .entries
                .iter()
                .filter(|e| e.state == EntryState::Waiting)
                .count(),
            colliders: self.physics.colliders.len(),
            terrain_cells: self.terrain.len(),
            models_ready: ready,
            models_pending: pending,
            model_failures: failed,
            triangles: self.triangles,
            bodies: self.bodies.len(),
            active_bodies: self.active_now,
            peak_active_bodies: self.peak_active,
            sensors: self.entries.iter().filter(|e| e.sensor.is_some()).count(),
            actors: self.actors.len(),
            steps: self.steps,
            step_p50: pct(0.5),
            step_p99: pct(0.99),
            step_max: times.last().copied().unwrap_or_default(),
            build_time: self.build_time,
        }
    }

    /// Models whose collision failed to load, with the reason.
    pub fn failures(&self) -> &[(String, String)] {
        &self.failures
    }
}

/// The occupant id of the player in [`CollisionWorld::sense`].
pub const PLAYER: u64 = 0;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::layers::LayerMask;
    use crate::player::{MoveInput, Player, PlayerConfig};
    use crate::testutil::{Body, NifWriter, rigid_body};

    /// A model with a 2 m box (top at 1 m), a static-layer body.
    fn box_model() -> Vec<u8> {
        let mut w = NifWriter::new();
        w.node(&[], 1, [0.0; 3], 1.0);
        w.collision_object(0, 2);
        w.block("bhkRigidBody", rigid_body(3, 1, [0.0; 3], 0.0, 7));
        w.box_shape([1.0, 1.0, 1.0], 0.0);
        w.bytes()
    }

    /// The box in a model that names a behavior graph.
    fn gate_model() -> Vec<u8> {
        let mut w = NifWriter::new();
        w.node(&[], 1, [0.0; 3], 1.0);
        w.collision_object(0, 2);
        w.block("bhkRigidBody", rigid_body(3, 1, [0.0; 3], 0.0, 7));
        w.box_shape([1.0, 1.0, 1.0], 0.0);
        // No name and no file (string -1), and not a skeleton's.
        w.block(
            "BSBehaviorGraphExtraData",
            [[0xFF; 4].as_slice(), &[0xFF; 4], &[0]].concat(),
        );
        w.bytes()
    }

    /// A door: a fixed frame post at x = 2 m and a leaf that the `Open`
    /// sequence moves along x. At rest the leaf's box is on the origin.
    fn door_model() -> Vec<u8> {
        let mut w = NifWriter::new();
        let (leaf, open, frame) = (w.string("Leaf"), w.string("Open"), w.string("Frame"));
        w.node(&[1, 5], -1, [0.0; 3], 1.0); // 0
        w.named_node(leaf, &[], 2, [0.0; 3]); // 1
        w.collision_object(1, 3); // 2
        w.block("bhkRigidBody", rigid_body(4, 2, [0.0; 3], 0.0, 7)); // 3
        w.box_shape([1.0, 0.25, 1.0], 0.0); // 4
        w.named_node(frame, &[], 6, [2.0 * crate::HAVOK_SCALE, 0.0, 0.0]); // 5
        w.collision_object(5, 7); // 6
        w.block("bhkRigidBody", rigid_body(8, 1, [0.0; 3], 0.0, 7)); // 7
        w.box_shape([0.25, 0.25, 1.0], 0.0); // 8
        w.sequence(open, leaf, 10); // 9
        w.transform_interpolator(11); // 10
        w.translation_data(&[[0.0; 3], [200.0, 0.0, 0.0]]); // 11
        w.bytes()
    }

    #[test]
    fn a_doors_leaf_follows_its_pose_and_the_frame_stays() {
        let mut w = world();
        let post = Vec3::new(2.0 * crate::HAVOK_SCALE, 0.0, 500.0);
        let leaf = Vec3::new(0.0, 0.0, 500.0);
        let there = leaf + Vec3::Y * 500.0;
        let solid = |w: &mut CollisionWorld, at| {
            w.physics.detect_collisions(&(), &());
            w.ground_below(at, 1000.0).is_some()
        };
        w.add_reference(9, "meshes/door.nif", at(0.0, 0.0, 0.0));
        assert!(w.settle(Duration::from_secs(5)));
        assert!(solid(&mut w, leaf) && solid(&mut w, post));
        // Open with no pose known: the leaf alone is gone.
        w.set_door(9, true, false);
        assert!(!solid(&mut w, leaf) && solid(&mut w, post));
        // Posed: the leaf is solid where the door has it.
        w.set_node_poses(9, &[(1, at(0.0, 500.0, 0.0))]);
        w.set_door(9, true, true);
        assert!(!solid(&mut w, leaf) && solid(&mut w, post));
        assert!(solid(&mut w, there));
        // Shut.
        w.set_node_poses(9, &[]);
        w.set_door(9, false, true);
        assert!(solid(&mut w, leaf) && !solid(&mut w, there));
        // A disabled reference has none of it.
        w.set_collision_enabled(9, false);
        assert!(!solid(&mut w, leaf) && !solid(&mut w, post));
    }

    /// A model without leaves loses all of it while it can be gone through.
    #[test]
    fn a_door_without_leaves_is_off_while_open() {
        let mut w = world();
        let probe = Vec3::new(0.0, 0.0, 500.0);
        w.add_reference(9, "meshes/box.nif", at(0.0, 0.0, 0.0));
        w.set_door(9, true, true);
        assert!(w.settle(Duration::from_secs(5)));
        w.physics.detect_collisions(&(), &());
        assert!(w.ground_below(probe, 1000.0).is_none());
        w.set_door(9, false, true);
        w.physics.detect_collisions(&(), &());
        assert!(w.ground_below(probe, 1000.0).is_some());
        w.set_door(404, true, true);
    }

    #[test]
    fn a_leaf_moving_into_a_character_gives_way_until_it_stands_clear() {
        let mut w = world();
        w.add_reference(9, "meshes/door.nif", at(0.0, 0.0, 0.0));
        assert!(w.settle(Duration::from_secs(5)));
        let stands = Vec3::new(0.0, 200.0, 0.0);
        w.set_actor(7, stands, 22.0, 128.0);
        let through = |w: &mut CollisionWorld| {
            w.step();
            w.queries()
                .cast_ray(
                    &Ray::new(
                        havok_point(stands + Vec3::new(-300.0, 0.0, 60.0)),
                        Vector::X,
                    ),
                    to_havok(600.0),
                    true,
                )
                .is_none()
        };
        let onto = [(1, at(0.0, 200.0, 0.0))];
        w.set_node_poses(9, &onto);
        w.set_door(9, true, true);
        assert!(through(&mut w), "it lets them through");
        // Long after the leaf came to rest.
        for _ in 0..LEAF_WATCH * 2 {
            assert!(through(&mut w));
        }
        w.move_actor(7, stands + Vec3::X * 400.0);
        assert!(!through(&mut w), "solid once nobody is in it");
        // Walked up to, a leaf at rest does not give way.
        w.move_actor(7, stands + Vec3::Y * 60.0);
        for _ in 0..3 {
            assert!(!through(&mut w));
        }
        assert!(w.doors_watched.is_empty(), "nothing left to look at");
    }

    #[test]
    fn an_open_leaf_stops_the_player_and_not_an_actor() {
        let mut w = world();
        w.add_reference(9, "meshes/door.nif", at(0.0, 0.0, 0.0));
        assert!(w.settle(Duration::from_secs(5)));
        let meets = |w: &mut CollisionWorld, me| {
            w.step();
            let from = havok_point(Vec3::new(-300.0, 0.0, 60.0));
            w.character_queries(me)
                .cast_ray(&Ray::new(from, Vector::X), to_havok(350.0), true)
                .is_some()
        };
        assert!(
            meets(&mut w, Some(PLAYER)) && meets(&mut w, Some(7)),
            "shut"
        );
        w.set_door(9, true, true);
        assert!(meets(&mut w, Some(PLAYER)), "open");
        assert!(!meets(&mut w, Some(7)) && !meets(&mut w, None));
        w.set_door(9, false, true);
        assert!(meets(&mut w, Some(7)), "shut again");
    }

    /// An actor held by a shut door walks on once it opens, whether or
    /// not its controller had gone to rest there.
    #[test]
    fn an_actor_held_by_a_door_walks_on_as_it_opens() {
        let mut w = world();
        w.add_reference(9, "meshes/door.nif", at(0.0, 0.0, 0.0));
        let floor = SharedShape::cuboid(50.0, 50.0, 0.5);
        w.insert_shape(floor, Vec3::new(0.0, 0.0, -to_game(0.5)));
        assert!(w.settle(Duration::from_secs(5)));
        let start = Vec3::new(0.0, -80.0, 4.0);
        w.set_actor(7, start, 22.0, 128.0);
        let mut p = Player::new(PlayerConfig::default(), start).with_capsule(7);
        p.set_rests(true);
        let walk = MoveInput {
            wish: Vec2::Y,
            facing: Vec2::Y,
            ..Default::default()
        };
        let run = |p: &mut Player, w: &mut CollisionWorld| {
            for _ in 0..120 {
                w.step();
                p.step(w, &walk, STEP);
            }
        };
        run(&mut p, &mut w);
        assert!(p.feet().y < 0.0, "stopped by it: {}", p.feet());
        w.set_door(9, true, true);
        run(&mut p, &mut w);
        assert!(p.feet().y > 50.0, "{}", p.feet());
    }

    /// Poses that are no number or far away leave the leaf where it can be.
    #[test]
    fn a_hostile_pose_does_no_harm() {
        let mut w = world();
        w.add_reference(9, "meshes/door.nif", at(0.0, 0.0, 0.0));
        assert!(w.settle(Duration::from_secs(5)));
        w.set_actor(7, Vec3::ZERO, 22.0, 128.0);
        for bad in [f32::NAN, f32::INFINITY, 1e30, -1e30, 0.0] {
            w.set_node_poses(9, &[(1, at(bad, bad, bad))]);
            w.set_door(9, true, true);
            w.step();
            w.set_node_poses(9, &[(1, Mat4::ZERO), (999, at(bad, 0.0, 0.0))]);
            w.set_door(9, false, false);
            w.step();
        }
    }

    /// `SKY_HAV_MAT_STONE` and `SKY_HAV_MAT_WOOD` (nif.xml).
    const STONE: u32 = 3_741_512_247;
    const WOOD: u32 = 500_811_281;

    /// A stone box and a wooden one beside it, in one list.
    fn stone_model() -> Vec<u8> {
        let mut w = NifWriter::new();
        w.node(&[], 1, [0.0; 3], 1.0);
        w.collision_object(0, 2);
        w.block("bhkRigidBody", rigid_body(3, 1, [0.0; 3], 0.0, 7));
        w.list(&[4, 5]);
        w.box_shape_of([1.0, 1.0, 1.0], 0.0, STONE);
        let mut m = [0.0f32; 16];
        (m[0], m[5], m[10], m[15]) = (1.0, 1.0, 1.0, 1.0);
        m[12] = 3.0;
        w.transform_shape(6, m);
        w.box_shape_of([1.0, 1.0, 1.0], 0.0, WOOD);
        w.bytes()
    }

    /// A wooden floor of one compressed-mesh quad, 1 m square.
    fn planks_model() -> Vec<u8> {
        let mut w = NifWriter::new();
        w.node(&[], 1, [0.0; 3], 1.0);
        w.collision_object(0, 2);
        w.block("bhkRigidBody", rigid_body(3, 1, [0.0; 3], 0.0, 7));
        w.mopp(4);
        w.cms(5);
        w.cms_data_grid_of(
            &[[0, 0, 0], [1000, 0, 0], [0, 1000, 0], [1000, 1000, 0]],
            &[4],
            &[0, 1, 2, 3],
            (1, 0),
            WOOD,
        );
        w.bytes()
    }

    /// The same box on the trigger layer.
    fn trigger_model() -> Vec<u8> {
        let mut w = NifWriter::new();
        w.node(&[], 1, [0.0; 3], 1.0);
        w.collision_object(0, 2);
        w.block("bhkRigidBody", rigid_body(3, 12, [0.0; 3], 0.0, 7));
        w.box_shape([1.0, 1.0, 1.0], 0.0);
        w.bytes()
    }

    /// A 0.5 m cube of `mass` kilograms on the clutter layer.
    fn clutter_model() -> Vec<u8> {
        let mut w = NifWriter::new();
        w.node(&[], 1, [0.0; 3], 1.0);
        w.collision_object(0, 2);
        w.block("bhkRigidBody", Body::new(3, 4, 5.0, 1).bytes());
        w.box_shape([0.25, 0.25, 0.25], 0.0);
        w.bytes()
    }

    /// A cube with no gravity and no damping.
    fn drifter_model() -> Vec<u8> {
        let mut w = NifWriter::new();
        w.node(&[], 1, [0.0; 3], 1.0);
        w.collision_object(0, 2);
        let body = Body {
            gravity_factor: 0.0,
            linear_damping: 0.0,
            angular_damping: 0.0,
            ..Body::new(3, 4, 5.0, 1)
        };
        w.block("bhkRigidBody", body.bytes());
        w.box_shape([0.25, 0.25, 0.25], 0.0);
        w.bytes()
    }

    pub(crate) fn world() -> CollisionWorld {
        let source: ModelSource = Arc::new(|p: &str| match p {
            "meshes/box.nif" => Ok(box_model()),
            "meshes/gate.nif" => Ok(gate_model()),
            "meshes/door.nif" => Ok(door_model()),
            "meshes/trigger.nif" => Ok(trigger_model()),
            "meshes/clutter.nif" => Ok(clutter_model()),
            "meshes/drifter.nif" => Ok(drifter_model()),
            "meshes/stone.nif" => Ok(stone_model()),
            "meshes/planks.nif" => Ok(planks_model()),
            _ => jointed_model(p).ok_or_else(|| format!("{p}: not found")),
        });
        CollisionWorld::new(source, 2, LayerMask::CHARACTER_DEFAULT)
    }

    fn at(x: f32, y: f32, z: f32) -> Mat4 {
        Mat4::from_translation(Vec3::new(x, y, z))
    }

    /// A wide floor whose top is at game z = 0.
    pub(in crate::world) fn floor(w: &mut CollisionWorld) {
        w.insert_shape(
            SharedShape::cuboid(50.0, 50.0, 1.0),
            Vec3::new(0.0, 0.0, -crate::HAVOK_SCALE),
        );
    }

    /// Activates every placed body (they start fixed, as placed).
    /// Wakes every placed body now (not spread over steps).
    fn wake_all(w: &mut CollisionWorld) {
        w.activate_all();
        while !w.activations.is_empty() {
            w.activate_queued();
        }
    }

    pub(in crate::world) fn steps(w: &mut CollisionWorld, n: usize) {
        for _ in 0..n {
            w.step();
        }
    }

    #[test]
    fn fixed_step_runs_at_sixty_hertz() {
        let mut f = FixedStep::default();
        assert_eq!(f.advance(0.010), 0);
        assert_eq!(f.advance(0.010), 1);
        assert!((f.alpha() - (0.02 - STEP) / STEP).abs() < 1e-4);
        // A long frame runs at most MAX_STEPS_PER_FRAME.
        assert_eq!(f.advance(1.0), MAX_STEPS_PER_FRAME);
        assert!(f.alpha() <= 1.0);
    }

    #[test]
    fn instances_gain_collision_once_built_and_lose_it_when_removed() {
        let mut w = world();
        w.add_instance("meshes/box.nif", at(1000.0, 0.0, 0.0));
        w.add_instance("meshes/missing.nif", at(0.0, 0.0, 0.0));
        assert!(!w.resident_around(Vec3::new(1000.0, 0.0, 0.0), 100.0));
        assert!(w.settle(Duration::from_secs(5)));
        assert!(w.resident_around(Vec3::new(1000.0, 0.0, 0.0), 100.0));
        let top = w
            .ground_below(Vec3::new(1000.0, 0.0, 500.0), 1000.0)
            .unwrap();
        assert!(
            (top - crate::HAVOK_SCALE).abs() < 0.1,
            "box top at 1 m: {top}"
        );
        assert_eq!(w.failures().len(), 1);
        assert_eq!(w.stats().colliders, 1);

        w.retain_instances(|m, _, _| m != "meshes/box.nif");
        w.update(Duration::from_millis(1));
        w.physics.detect_collisions(&(), &());
        assert!(
            w.ground_below(Vec3::new(1000.0, 0.0, 500.0), 1000.0)
                .is_none()
        );
        assert_eq!(w.stats().colliders, 0);
    }

    #[test]
    fn scaled_and_rotated_instances() {
        let mut w = world();
        let xf = Mat4::from_scale_rotation_translation(
            Vec3::splat(2.0),
            glam::Quat::from_rotation_z(0.7),
            Vec3::new(0.0, 0.0, 100.0),
        );
        w.add_instance("meshes/box.nif", xf);
        assert!(w.settle(Duration::from_secs(5)));
        let top = w.ground_below(Vec3::new(0.0, 0.0, 1000.0), 2000.0).unwrap();
        assert!(
            (top - (100.0 + 2.0 * crate::HAVOK_SCALE)).abs() < 0.2,
            "{top}"
        );
    }

    #[test]
    fn a_ground_hit_gives_the_havok_material_of_the_piece_under_the_ray() {
        let mut w = world();
        w.add_terrain(7, Vec2::new(0.0, 0.0), vec![-200.0; 33 * 33], [false; 4]);
        w.add_instance("meshes/stone.nif", at(1000.0, 0.0, 0.0));
        w.add_instance("meshes/planks.nif", at(-2000.0, 0.0, 0.0));
        assert!(w.settle(Duration::from_secs(5)));
        let below = |x: f32, y: f32| w.ground_hit_below(Vec3::new(x, y, 500.0), 2000.0);
        // The landscape has no Havok material (its LTEX says it).
        assert_eq!(below(100.0, 100.0).unwrap().material, None);
        // The stone box, then the wooden one 3 m along x.
        assert_eq!(below(1000.0, 0.0).unwrap().material, Some(STONE));
        let wood_x = 1000.0 + 3.0 * crate::HAVOK_SCALE;
        assert_eq!(below(wood_x, 0.0).unwrap().material, Some(WOOD));
        // The compressed mesh's chunk material.
        let floor = below(-2000.0 + 30.0, 30.0).unwrap();
        assert!(matches!(floor.surface, HitSurface::Instance { .. }));
        assert_eq!(floor.material, Some(WOOD));
    }

    #[test]
    fn a_ground_hit_names_the_terrain_cell_or_the_instance_under_the_ray() {
        let mut w = world();
        w.add_terrain(7, Vec2::new(0.0, 0.0), vec![-200.0; 33 * 33], [false; 4]);
        w.add_instance("meshes/box.nif", at(1000.0, 0.0, 0.0));
        assert!(w.settle(Duration::from_secs(5)));
        let hit = w
            .ground_hit_below(Vec3::new(100.0, 100.0, 500.0), 2000.0)
            .unwrap();
        assert_eq!(hit.surface, HitSurface::Terrain(7));
        assert!((hit.z + 200.0).abs() < 0.1, "{}", hit.z);
        let hit = w
            .ground_hit_below(Vec3::new(1000.0, 0.0, 500.0), 2000.0)
            .unwrap();
        match hit.surface {
            HitSurface::Instance { model, .. } => assert_eq!(&*model, "meshes/box.nif"),
            other => panic!("{other:?}"),
        }
        assert!((hit.z - crate::HAVOK_SCALE).abs() < 0.1, "{}", hit.z);
        assert!(
            w.ground_hit_below(Vec3::new(5000.0, 5000.0, 500.0), 2000.0)
                .is_none()
        );
    }

    #[test]
    fn triggers_do_not_block() {
        let mut w = world();
        w.add_instance("meshes/trigger.nif", at(0.0, 0.0, 0.0));
        assert!(w.settle(Duration::from_secs(5)));
        assert!(w.ground_below(Vec3::new(0.0, 0.0, 500.0), 1000.0).is_none());
        assert_eq!(w.stats().sensors, 1);
    }

    #[test]
    fn terrain_is_built_on_workers_and_replaced_by_key() {
        let mut w = world();
        let flat = vec![-200.0f32; 33 * 33];
        w.add_terrain(7, Vec2::new(0.0, 0.0), flat, [false; 4]);
        assert!(!w.resident_around(Vec3::new(100.0, 100.0, 0.0), 10.0));
        assert!(w.settle(Duration::from_secs(5)));
        let g = w
            .ground_below(Vec3::new(100.0, 100.0, 0.0), 1000.0)
            .unwrap();
        assert!((g + 200.0).abs() < 0.1, "{g}");
        w.add_terrain(7, Vec2::new(0.0, 0.0), vec![50.0; 33 * 33], [false; 4]);
        assert!(w.settle(Duration::from_secs(5)));
        let g = w
            .ground_below(Vec3::new(100.0, 100.0, 1000.0), 2000.0)
            .unwrap();
        assert!((g - 50.0).abs() < 0.1, "{g}");
        assert_eq!(w.stats().terrain_cells, 1);
        w.remove_terrain(7);
        assert_eq!(w.stats().colliders, 0);
    }

    #[test]
    fn built_terrain_is_inserted_within_the_budget() {
        let mut w = world();
        for k in 0..12 {
            w.add_terrain(
                k,
                Vec2::new(k as f32 * 4096.0, 0.0),
                vec![0.0; 33 * 33],
                [false; 4],
            );
        }
        let t = Instant::now();
        while w.terrain_ready.len() < 12 && t.elapsed() < Duration::from_secs(10) {
            if let Some(d) = w.loader.wait(Duration::from_millis(20)) {
                w.apply(d);
            }
        }
        assert_eq!(w.terrain_ready.len(), 12, "built");
        assert_eq!(w.stats().colliders, 0);
        w.update(Duration::ZERO);
        assert_eq!(w.stats().colliders, MIN_INSERTS, "one slice of the work");
        assert!(w.settle(Duration::from_secs(5)));
        assert_eq!(w.stats().colliders, 12);
    }

    #[test]
    fn a_transform_that_is_not_a_number_has_no_collision() {
        let mut w = world();
        w.add_instance("meshes/box.nif", at(f32::NAN, 0.0, 0.0));
        w.add_instance(
            "meshes/box.nif",
            Mat4::from_scale(Vec3::new(f32::INFINITY, 1.0, 1.0)),
        );
        w.add_instance("meshes/box.nif", Mat4::ZERO);
        assert!(w.settle(Duration::from_secs(5)));
        assert_eq!(w.stats().colliders, 0);
        assert_eq!(w.stats().models_pending, 0);
        assert_eq!(w.stats().waiting, 0);
    }

    #[test]
    fn references_are_replaced_and_removed_by_key() {
        let mut w = world();
        w.add_reference(5, "meshes/box.nif", at(0.0, 0.0, 0.0));
        w.add_instance("meshes/box.nif", at(500.0, 0.0, 0.0));
        w.add_reference(5, "meshes/box.nif", at(1000.0, 0.0, 0.0));
        assert!(w.settle(Duration::from_secs(5)));
        assert_eq!(w.stats().instances, 2);
        assert_eq!(w.stats().colliders, 2);
        // Retaining only touches the anonymous ones.
        w.retain_instances(|_, _, _| false);
        assert_eq!(w.stats().instances, 1);
        assert!(w.remove_references(&[5]).is_empty());
        assert_eq!(w.stats().instances, 0);
        assert_eq!(w.stats().colliders, 0);
    }

    #[test]
    fn a_doors_collision_follows_its_open_state() {
        let mut w = world();
        let probe = Vec3::new(0.0, 0.0, 500.0);
        w.add_reference(9, "meshes/box.nif", at(0.0, 0.0, 0.0));
        // Opened while its shapes are still being built.
        w.set_collision_enabled(9, false);
        assert!(w.settle(Duration::from_secs(5)));
        assert!(w.ground_below(probe, 1000.0).is_none(), "open");
        w.set_collision_enabled(9, true);
        w.physics.detect_collisions(&(), &());
        assert!(w.ground_below(probe, 1000.0).is_some(), "closed");
        w.set_collision_enabled(9, false);
        assert!(w.ground_below(probe, 1000.0).is_none(), "open again");
        // Unknown references are ignored.
        w.set_collision_enabled(404, false);
    }

    #[test]
    fn an_animated_models_collision_follows_its_nodes() {
        let mut w = world();
        let probe = Vec3::new(0.0, 0.0, 500.0);
        let node = 0;
        let lifted = [(node, at(1000.0, 0.0, 0.0))];
        // Moved while its shapes are still being built; the scale scales
        // the way the node went.
        let twice = Mat4::from_scale(Vec3::splat(2.0));
        w.add_reference(9, "meshes/gate.nif", twice);
        w.set_node_poses(9, &lifted);
        assert!(w.settle(Duration::from_secs(5)));
        w.physics.detect_collisions(&(), &());
        assert!(w.ground_below(probe, 1000.0).is_none(), "moved away");
        let there = probe + Vec3::X * 2000.0;
        assert!(w.ground_below(there, 1000.0).is_some());
        // Back at rest.
        w.set_node_poses(9, &[]);
        w.physics.detect_collisions(&(), &());
        assert!(w.ground_below(probe, 1000.0).is_some());
        // Nonsense leaves it where it is placed; unknown keys are ignored.
        w.set_node_poses(9, &[(node, at(f32::NAN, 0.0, 0.0))]);
        w.set_node_poses(404, &lifted);
        w.physics.detect_collisions(&(), &());
        assert!(w.ground_below(probe, 1000.0).is_some());
    }

    #[test]
    fn clutter_falls_settles_and_sleeps() {
        let mut w = world();
        floor(&mut w);
        w.add_reference(3, "meshes/clutter.nif", at(0.0, 0.0, 200.0));
        assert!(w.settle(Duration::from_secs(5)));
        assert!(
            w.take_promoted().is_empty(),
            "placed: not a moving body yet"
        );
        wake_all(&mut w);
        let promoted = w.take_promoted();
        assert_eq!(promoted.len(), 1);
        assert_eq!(promoted[0].key, 3);
        assert_eq!(promoted[0].original, at(0.0, 0.0, 200.0));
        assert!(w.take_promoted().is_empty());
        assert_eq!(w.stats().bodies, 1);

        steps(&mut w, 60 * 8);
        let u = w.take_pose_updates(1.0);
        assert_eq!(u.len(), 1);
        let u = &u[0];
        assert_eq!(u.key, 3);
        assert!(u.asleep, "at rest after 8 s");
        let rest = 0.25 * crate::HAVOK_SCALE;
        assert!((u.position.z - rest).abs() < 2.0, "{}", u.position.z);
        assert!(
            u.position.truncate().length() < 10.0,
            "landed in place {:?}",
            u.position
        );
        assert_eq!(w.stats().active_bodies, 0);
        // Nothing more to report while it rests.
        assert!(w.take_pose_updates(1.0).is_empty());
        let before = u.position;
        steps(&mut w, 120);
        assert_eq!(w.take_pose_updates(1.0).len(), 0);
        assert!(before.distance(u.position) < 1e-3);
    }

    #[test]
    fn a_falling_body_is_drawn_between_its_last_two_steps() {
        let mut w = world();
        floor(&mut w);
        w.add_reference(3, "meshes/clutter.nif", at(0.0, 0.0, 500.0));
        assert!(w.settle(Duration::from_secs(5)));
        wake_all(&mut w);
        steps(&mut w, 10);
        let a = w.take_pose_updates(0.0);
        let b = w.take_pose_updates(1.0);
        let mid = w.take_pose_updates(0.5);
        let z = |u: &[PoseUpdate]| u[0].transform.w_axis.z;
        assert!(
            z(&a) > z(&mid) && z(&mid) > z(&b),
            "{} {} {}",
            z(&a),
            z(&mid),
            z(&b)
        );
        assert!(!a[0].asleep);
    }

    #[test]
    fn bodies_keep_their_authored_mass() {
        let mut w = world();
        w.add_reference(3, "meshes/clutter.nif", at(0.0, 0.0, 200.0));
        assert!(w.settle(Duration::from_secs(5)));
        let m: f32 = w.physics.bodies.iter().map(|(_, b)| b.mass()).sum();
        assert!((m - 5.0).abs() < 0.05, "{m}");
    }

    #[test]
    fn the_cap_puts_slow_bodies_to_sleep_farthest_first_but_never_a_moving_one() {
        let mut w = world();
        w.set_max_active(2);
        w.set_focus(Vec3::ZERO);
        // No gravity, no damping: only a push moves them.
        for k in 0..5u64 {
            w.add_reference(k, "meshes/drifter.nif", at(k as f32 * 300.0, 0.0, 500.0));
        }
        assert!(w.settle(Duration::from_secs(5)));
        let handles: Vec<(u64, ColliderHandle)> = w
            .physics
            .colliders
            .iter()
            .filter_map(|(h, c)| Some((u64::try_from(c.user_data).ok()?, h)))
            .collect();
        let push = |w: &mut CollisionWorld, key: u64, v: f32| {
            let h = handles.iter().find(|(k, _)| *k == key).unwrap().1;
            w.push(h, Vector::new(1.0, 0.0, 0.0), v / 0.94, 80.0, None);
        };
        // Four creep, the farthest one flies.
        for k in 0..4 {
            push(&mut w, k, 0.2);
        }
        push(&mut w, 4, 2.0);
        // Over the cap, but nothing may freeze before it has slowed.
        steps(&mut w, 5);
        assert_eq!(w.stats().active_bodies, 5);
        steps(&mut w, 60);
        let ups = w.take_pose_updates(1.0);
        let awake: Vec<u64> = ups.iter().filter(|u| !u.asleep).map(|u| u.key).collect();
        // The cap spared the mover although it is the farthest; of the
        // creepers the nearest stays.
        assert_eq!(awake, vec![0, 4]);
        assert_eq!(w.stats().active_bodies, 2);
        assert_eq!(w.stats().peak_active_bodies, 5);
    }

    #[test]
    fn falling_bodies_over_the_cap_keep_falling() {
        let mut w = world();
        floor(&mut w);
        w.set_max_active(2);
        w.set_focus(Vec3::ZERO);
        for k in 0..6u64 {
            w.add_reference(k, "meshes/clutter.nif", at(k as f32 * 100.0, 0.0, 500.0));
        }
        assert!(w.settle(Duration::from_secs(5)));
        wake_all(&mut w);
        // 0.5 s into the fall: all six move.
        steps(&mut w, 30);
        let ups = w.take_pose_updates(1.0);
        assert_eq!(ups.len(), 6);
        assert!(ups.iter().all(|u| !u.asleep && u.position.z < 500.0));
        // They land, and sleep.
        steps(&mut w, 10 * 60);
        assert_eq!(w.stats().active_bodies, 0);
        let ups = w.take_pose_updates(1.0);
        assert!(ups.iter().all(|u| u.position.z < 100.0), "{ups:?}");
    }

    #[test]
    fn a_hanging_body_takes_no_place_among_those_the_cap_puts_to_sleep() {
        let mut w = world();
        floor(&mut w);
        w.set_max_active(1);
        w.set_focus(Vec3::ZERO);
        // The farthest is in mid air, the two others lie on the floor, and
        // all three count as slow for long enough for the cap.
        for (k, x, z) in [(1u64, 900.0, 500.0), (2, 300.0, 17.8), (3, 0.0, 17.8)] {
            w.add_reference(k, "meshes/clutter.nif", at(x, 0.0, z));
        }
        assert!(w.settle(Duration::from_secs(5)));
        wake_all(&mut w);
        for d in w.bodies.values_mut() {
            d.still_steps = CAP_SLOW_STEPS;
        }
        w.step();
        assert_eq!(w.stats().active_bodies, 1);
    }

    #[test]
    fn placed_bodies_start_fixed_at_their_placed_pose_until_touched() {
        let mut w = world();
        w.set_focus(Vec3::ZERO);
        w.add_reference(1, "meshes/clutter.nif", at(0.0, 0.0, 500.0));
        w.add_reference(2, "meshes/clutter.nif", at(3000.0, 0.0, 500.0));
        assert!(w.settle(Duration::from_secs(5)));
        steps(&mut w, 30);
        assert_eq!(w.stats().bodies, 2);
        assert_eq!(w.stats().active_bodies, 0);
        assert!(w.take_pose_updates(1.0).is_empty(), "nothing moved");
        // An impulse wakes one of them, which falls; the other stays.
        let h = w
            .physics
            .colliders
            .iter()
            .find(|(_, c)| c.user_data == 1)
            .map(|(h, _)| h)
            .unwrap();
        w.push(h, Vector::new(1.0, 0.0, 0.0), 1.0, 80.0, None);
        steps(&mut w, 30);
        let ups = w.take_pose_updates(1.0);
        assert_eq!(ups.len(), 1, "{ups:?}");
        assert_eq!(ups[0].key, 1);
        assert!(ups[0].position.z < 500.0);
    }

    /// Pushes the placed body of reference `key`.
    fn push_key(w: &mut CollisionWorld, key: u64, dir: Vector, speed: f32) {
        let h = w
            .physics
            .colliders
            .iter()
            .find(|(_, c)| c.user_data == u128::from(key))
            .map(|(h, _)| h)
            .unwrap();
        w.push(h, dir, speed, 80.0, None);
    }

    #[test]
    fn a_pushed_body_wakes_the_placed_body_it_runs_into() {
        let mut w = world();
        floor(&mut w);
        // Two cubes on the floor a hand apart, and a third far away.
        w.add_reference(1, "meshes/clutter.nif", at(0.0, 0.0, 17.6));
        w.add_reference(2, "meshes/clutter.nif", at(40.0, 0.0, 17.6));
        w.add_reference(3, "meshes/clutter.nif", at(2000.0, 0.0, 17.6));
        assert!(w.settle(Duration::from_secs(5)));
        steps(&mut w, 5);
        assert!(w.take_pose_updates(1.0).is_empty());
        push_key(&mut w, 1, Vector::new(1.0, 0.0, 0.0), 4.0);
        let mut seen: HashMap<u64, Vec3> = HashMap::new();
        for _ in 0..90 {
            w.step();
            for u in w.take_pose_updates(1.0) {
                seen.insert(u.key, u.position);
            }
        }
        let two = seen.get(&2).expect("the cube it hit woke");
        assert!(two.x > 45.0, "and was pushed on: {two:?}");
        assert!(!seen.contains_key(&3), "the far one is untouched");
        let promoted: Vec<u64> = w.take_promoted().iter().map(|p| p.key).collect();
        assert!(promoted.contains(&1) && promoted.contains(&2));
    }

    #[test]
    fn taking_a_reference_away_wakes_what_rests_on_it() {
        let mut w = world();
        // No floor: a cheese wheel (1) held as placed, a wedge (2) resting
        // on it, another (3) touching its side, and one far away (4).
        w.add_reference(1, "meshes/clutter.nif", at(0.0, 0.0, 500.0));
        w.add_reference(2, "meshes/clutter.nif", at(0.0, 0.0, 535.6));
        w.add_reference(3, "meshes/clutter.nif", at(35.5, 0.0, 500.0));
        w.add_reference(4, "meshes/clutter.nif", at(3000.0, 0.0, 500.0));
        assert!(w.settle(Duration::from_secs(5)));
        steps(&mut w, 5);
        assert!(w.take_pose_updates(1.0).is_empty(), "all held as placed");
        // The player picks the wheel up.
        w.remove_references(&[1]);
        steps(&mut w, 30);
        let ups = w.take_pose_updates(1.0);
        let z = |k: u64| ups.iter().find(|u| u.key == k).map(|u| u.position.z);
        assert!(z(2).is_some_and(|z| z < 530.0), "the wedge fell: {ups:?}");
        assert!(z(3).is_some(), "the one beside it woke: {ups:?}");
        assert!(z(4).is_none(), "the far one was not woken");
    }

    #[test]
    fn replacing_a_reference_wakes_what_rests_on_it_only_once_the_new_one_collides() {
        let mut w = world();
        // No floor: a wedge (2) rests on a wheel (1), held as placed.
        w.add_reference(1, "meshes/clutter.nif", at(0.0, 0.0, 500.0));
        w.add_reference(2, "meshes/clutter.nif", at(0.0, 0.0, 535.6));
        assert!(w.settle(Duration::from_secs(5)));
        steps(&mut w, 5);
        assert!(w.take_pose_updates(1.0).is_empty(), "all held as placed");
        // The wheel is replaced (its model reloads): until the new one is
        // in the world the wedge stays put instead of falling unsupported.
        w.add_reference(1, "meshes/clutter.nif", at(0.0, 0.0, 500.0));
        steps(&mut w, 30);
        let ups = w.take_pose_updates(1.0);
        assert!(ups.iter().all(|u| u.key != 2), "woke early: {ups:?}");
        // Once it collides the wedge wakes.
        assert!(w.settle(Duration::from_secs(5)));
        steps(&mut w, 1);
        let wedge = w.by_key[&instance_of(2)];
        let h = w.entries[wedge].bodies[0];
        assert!(
            w.physics.bodies[h].is_dynamic(),
            "the wedge woke once its support was back"
        );
    }

    #[test]
    fn a_replaced_reference_whose_model_fails_still_wakes_what_rested_on_it() {
        let mut w = world();
        w.add_reference(1, "meshes/clutter.nif", at(0.0, 0.0, 500.0));
        w.add_reference(2, "meshes/clutter.nif", at(0.0, 0.0, 535.6));
        assert!(w.settle(Duration::from_secs(5)));
        steps(&mut w, 5);
        w.add_reference(1, "meshes/missing.nif", at(0.0, 0.0, 500.0));
        assert!(w.settle(Duration::from_secs(5)));
        steps(&mut w, 30);
        let ups = w.take_pose_updates(1.0);
        let z = |k: u64| ups.iter().find(|u| u.key == k).map(|u| u.position.z);
        assert!(z(2).is_some_and(|z| z < 530.0), "the wedge fell: {ups:?}");
    }

    #[test]
    fn a_body_loses_its_support_and_falls_when_what_it_rests_on_moves_away() {
        let mut w = world();
        // No floor: the cube under the plate falls as soon as it is
        // activated, the plate (touching it, placed) follows.
        w.add_reference(1, "meshes/clutter.nif", at(0.0, 0.0, 500.0));
        w.add_reference(2, "meshes/clutter.nif", at(0.0, 0.0, 535.6));
        w.add_reference(3, "meshes/clutter.nif", at(3000.0, 0.0, 500.0));
        assert!(w.settle(Duration::from_secs(5)));
        steps(&mut w, 5);
        assert!(w.take_pose_updates(1.0).is_empty(), "all held as placed");
        assert!(w.activate(1));
        steps(&mut w, 30);
        let ups = w.take_pose_updates(1.0);
        let z = |k: u64| ups.iter().find(|u| u.key == k).map(|u| u.position.z);
        assert!(z(1).is_some_and(|z| z < 500.0));
        assert!(z(2).is_some_and(|z| z < 530.0), "the plate fell: {ups:?}");
        assert!(z(3).is_none(), "the far cube was not woken");
    }

    #[test]
    fn a_body_woken_inside_another_does_not_wake_it_into_a_blast() {
        let mut w = world();
        floor(&mut w);
        // Two items a hand deep into one another, as at load.
        w.add_reference(1, "meshes/clutter.nif", at(0.0, 0.0, 17.6));
        w.add_reference(2, "meshes/clutter.nif", at(8.0, 0.0, 23.6));
        assert!(w.settle(Duration::from_secs(5)));
        steps(&mut w, 5);
        assert!(w.activate(1));
        // While they are deep in one another the second one stays held.
        steps(&mut w, 2);
        let ups = w.take_pose_updates(1.0);
        assert!(ups.iter().all(|u| u.key != 2), "{ups:?}");
        // Later, whatever wakes, nothing is thrown about.
        steps(&mut w, 10 * 60);
        assert_eq!(w.stats().active_bodies, 0);
        let ups = w.take_pose_updates(1.0);
        assert!(
            ups.iter().all(|u| u.position.length() < 400.0),
            "nothing flew: {ups:?}"
        );
    }

    #[test]
    fn bodies_placed_overlapping_stay_put_instead_of_being_thrown_apart() {
        let mut w = world();
        floor(&mut w);
        // Two clutter items a hand deep into one another, and one in the
        // floor: the way a broom ends up inside a floor trim.
        w.add_reference(1, "meshes/clutter.nif", at(0.0, 0.0, 10.0));
        w.add_reference(2, "meshes/clutter.nif", at(8.0, 0.0, 16.0));
        w.add_reference(3, "meshes/clutter.nif", at(400.0, 0.0, -20.0));
        assert!(w.settle(Duration::from_secs(5)));
        steps(&mut w, 10 * 60);
        assert_eq!(w.stats().active_bodies, 0);
        let ups = w.take_pose_updates(1.0);
        assert!(ups.is_empty(), "nothing moved: {ups:?}");
    }

    /// A reference made at play has bits where the part number goes: its
    /// body is still its own, and goes with it.
    #[test]
    fn a_reference_made_at_play_falls_under_its_own_key_and_goes_with_it() {
        let made = (0x3fff_ffff_u64 << 32) | 7;
        assert_eq!(instance_of(draw_id(made, 3)), made);
        assert_eq!(part_of(draw_id(made, REST_PART)), REST_PART);
        assert_eq!(draw_id(made, 0), made);
        let mut w = world();
        floor(&mut w);
        w.add_reference(made, "meshes/clutter.nif", at(0.0, 0.0, 200.0));
        // Asked before its shapes are built.
        w.release(made);
        assert!(w.settle(Duration::from_secs(5)));
        steps(&mut w, 120);
        let ups = w.take_pose_updates(1.0);
        assert!(
            ups.iter().any(|u| u.key == made && u.position.z < 150.0),
            "it fell: {ups:?}"
        );
        assert_eq!(
            w.body_states()
                .iter()
                .map(|b| (b.key, b.part))
                .collect::<Vec<_>>(),
            [(made, 0)]
        );
        assert_eq!(w.take_promoted().len(), 1);
        assert_eq!(w.remove_references(&[made]), [made]);
        assert_eq!(w.stats().bodies, 0);
        assert_eq!(w.stats().instances, 0);
    }

    #[test]
    fn a_body_that_falls_out_of_the_world_goes_back_where_it_was_placed() {
        let mut w = world();
        // No floor: a woken body falls forever.
        w.add_reference(1, "meshes/clutter.nif", at(0.0, 0.0, 500.0));
        assert!(w.settle(Duration::from_secs(5)));
        wake_all(&mut w);
        steps(&mut w, 30 * 60);
        assert_eq!(w.stats().active_bodies, 0);
        let ups = w.take_pose_updates(1.0);
        let u = ups.iter().find(|u| u.key == 1).expect("reported");
        assert!(u.asleep);
        assert!(
            (u.position - Vec3::new(0.0, 0.0, 500.0)).length() < 0.01,
            "{u:?}"
        );
    }

    #[test]
    fn a_long_fall_onto_ground_lands_instead_of_going_back_where_it_was_placed() {
        let mut w = world();
        // The ground is deeper than FALL_LIMIT below the placed pose: a
        // shaft, not a hole in the world.
        w.insert_shape(
            SharedShape::cuboid(50.0, 50.0, 1.0),
            Vec3::new(0.0, 0.0, -3000.0 - crate::HAVOK_SCALE),
        );
        w.add_reference(1, "meshes/clutter.nif", at(0.0, 0.0, 500.0));
        assert!(w.settle(Duration::from_secs(5)));
        steps(&mut w, 2);
        wake_all(&mut w);
        steps(&mut w, 30 * 60);
        let ups = w.take_pose_updates(1.0);
        let u = ups.iter().find(|u| u.key == 1).expect("reported");
        assert!(
            u.position.z < -2900.0 && u.position.z > -3100.0,
            "it landed on the ground below: {u:?}"
        );
    }

    #[test]
    fn a_body_that_jitters_in_place_is_put_to_sleep_too() {
        let mut w = world();
        // No gravity, no damping: only the pushes move it.
        w.add_reference(1, "meshes/drifter.nif", at(0.0, 0.0, 500.0));
        assert!(w.settle(Duration::from_secs(5)));
        let h = w.physics.colliders.iter().next().map(|(h, _)| h).unwrap();
        // A speed above the settling bounds that reverses every step: it
        // never holds still by speed, yet it goes nowhere.
        for i in 0..(6 * 60) {
            let dir = if i % 2 == 0 { 1.0 } else { -1.0 };
            w.push(h, Vector::new(dir, 0.0, 0.0), 0.4 / 0.94, 80.0, None);
            steps(&mut w, 1);
        }
        assert_eq!(w.stats().active_bodies, 0);
        let u = w.take_pose_updates(1.0);
        assert!(
            u.iter().all(|u| u.asleep && u.position.x.abs() < 3.0),
            "{u:?}"
        );
    }

    #[test]
    fn a_body_that_shakes_about_one_place_is_put_to_sleep_too() {
        let mut w = world();
        // No gravity, no damping: only the pushes move it, to and fro over
        // more than SETTLE_DISTANCE, always faster than SETTLE_LINEAR.
        w.add_reference(1, "meshes/drifter.nif", at(0.0, 0.0, 500.0));
        assert!(w.settle(Duration::from_secs(5)));
        let h = w.physics.colliders.iter().next().map(|(h, _)| h).unwrap();
        wake_all(&mut w);
        let mut awake = SLOW_SETTLE_STEPS + 120;
        for i in 0..awake {
            // 0.5 m/s for half a second each way: 0.25 m.
            let dir = if (i / 30) % 2 == 0 { 0.5 } else { -0.5 };
            let body = w.physics.colliders.get(h).and_then(|c| c.parent()).unwrap();
            w.physics.bodies[body].set_linvel(Vector::new(dir, 0.0, 0.0), false);
            steps(&mut w, 1);
            if w.physics.bodies[body].is_sleeping() {
                awake = i;
                break;
            }
        }
        assert!(
            (SLOW_SETTLE_STEPS - 2..SLOW_SETTLE_STEPS + 60).contains(&awake),
            "asleep after {awake} steps"
        );
    }

    #[test]
    fn a_blow_on_a_settled_body_is_not_taken_away_again() {
        let mut w = world();
        w.add_reference(1, "meshes/drifter.nif", at(0.0, 0.0, 500.0));
        assert!(w.settle(Duration::from_secs(5)));
        wake_all(&mut w);
        steps(&mut w, 2);
        // As one slept on its own among awake ones: its counts stand.
        let d = w.bodies.get_mut(&1).unwrap();
        (d.still_steps, d.place_steps) = (SETTLE_STEPS, SLOW_SETTLE_STEPS);
        assert!(w.kick(1, Vec3::new(35.0, 0.0, 0.0)));
        steps(&mut w, 60);
        let x = w.take_pose_updates(1.0)[0].position.x;
        assert!((x - 35.0).abs() < 3.0, "{x}");
    }

    #[test]
    fn a_body_whose_support_is_kicked_away_does_not_sleep_in_the_air() {
        // Two cubes and three, the lowest kicked: fast, and so slowly that
        // it is still under the others when it has nearly stopped. Then
        // those left touch each other: one kicked from the middle, and the
        // lowest taken away (no speed).
        for (cubes, gone, speed) in [
            (2, 1, 700.0),
            (2, 1, 200.0),
            (3, 1, 700.0),
            (3, 1, 200.0),
            (5, 3, 900.0),
            (4, 1, 0.0),
            (6, 1, 0.0),
        ] {
            let mut w = world();
            floor(&mut w);
            for k in 1..=cubes {
                let z = 17.6 + 35.4 * (k - 1) as f32;
                w.add_reference(k, "meshes/clutter.nif", at(0.0, 0.0, z));
            }
            assert!(w.settle(Duration::from_secs(5)));
            wake_all(&mut w);
            steps(&mut w, (SLOW_SETTLE_STEPS + 60) as usize);
            assert!(w.take_pose_updates(1.0).iter().all(|u| u.asleep));
            // As after a long rest: their counts stand.
            for k in 2..=cubes {
                let d = w.bodies.get_mut(&k).unwrap();
                (d.still_steps, d.place_steps) = (SETTLE_STEPS, SLOW_SETTLE_STEPS);
            }
            if speed > 0.0 {
                assert!(w.kick(gone, Vec3::new(speed, 0.0, 0.0)));
            } else {
                w.remove_references(&[gone]);
            }
            let mut last: HashMap<u64, Vec3> = HashMap::new();
            for _ in 0..600 {
                w.step();
                last.extend(w.take_pose_updates(1.0).iter().map(|u| (u.key, u.position)));
            }
            // Each rests on the floor or over what is under it.
            for k in gone + 1..=cubes {
                let me = last[&k];
                let over = |at: &Vec3| {
                    me.z - at.z < 40.0 && (me.truncate() - at.truncate()).length() < 36.0
                };
                let mut lower = last.values().filter(|at| at.z < me.z);
                let held = me.z < 25.0 || lower.any(over);
                assert!(held, "{cubes} cubes at {speed}: {k} hangs at {last:?}");
            }
        }
    }

    #[test]
    fn settling_inserts_in_the_order_things_were_added_whatever_builds_first() {
        // The first model builds slowly, the others at once, on four
        // workers: the bodies still come into being in the order added.
        let model = clutter_model();
        let src: ModelSource = Arc::new(move |p: &str| {
            if p == "meshes/slow.nif" {
                std::thread::sleep(Duration::from_millis(80));
            }
            match p {
                "meshes/slow.nif" | "meshes/clutter.nif" => Ok(model.clone()),
                _ => Err(format!("{p}: none")),
            }
        });
        let mut w = CollisionWorld::new(src, 4, LayerMask::CHARACTER_DEFAULT);
        w.add_reference(1, "meshes/slow.nif", at(0.0, 0.0, 300.0));
        w.add_reference(2, "meshes/clutter.nif", at(300.0, 0.0, 300.0));
        w.add_reference(3, "meshes/slow.nif", at(600.0, 0.0, 300.0));
        w.add_reference(4, "meshes/clutter.nif", at(900.0, 0.0, 300.0));
        assert!(w.settle(Duration::from_secs(5)));
        // The bodies are in the order they were added.
        let keys: Vec<u64> = w
            .physics
            .bodies
            .iter()
            .map(|(_, b)| b.user_data as u64)
            .collect();
        assert_eq!(keys, vec![1, 2, 3, 4]);
    }

    #[test]
    fn surfaces_combine_by_product_and_the_centre_of_mass_is_authored() {
        use crate::testutil::Body;
        // A box with an authored centre of mass off the middle, on a floor
        // with its own friction and restitution.
        let mut source = NifWriter::new();
        source.node(&[], 1, [0.0; 3], 1.0);
        source.collision_object(0, 2);
        let body = Body {
            friction: 0.8,
            restitution: 0.5,
            center: [0.1, 0.0, 0.05],
            ..Body::new(3, 4, 5.0, 3)
        };
        source.block("bhkRigidBody", body.bytes());
        source.box_shape([0.25, 0.25, 0.25], 0.0);
        let item = source.bytes();
        let mut source = NifWriter::new();
        source.node(&[], 1, [0.0; 3], 1.0);
        source.collision_object(0, 2);
        let slab = Body {
            friction: 0.6,
            restitution: 0.3,
            ..Body::new(3, 1, 0.0, 7)
        };
        source.block("bhkRigidBody", slab.bytes());
        source.box_shape([5.0, 5.0, 0.5], 0.0);
        let floor = source.bytes();
        let src: ModelSource = Arc::new(move |p: &str| match p {
            "meshes/item.nif" => Ok(item.clone()),
            "meshes/slab.nif" => Ok(floor.clone()),
            _ => Err(format!("{p}: none")),
        });
        let mut w = CollisionWorld::new(src, 1, LayerMask::CHARACTER_DEFAULT);
        w.add_instance("meshes/slab.nif", at(0.0, 0.0, -35.0));
        w.add_reference(1, "meshes/item.nif", at(0.0, 0.0, 300.0));
        assert!(w.settle(Duration::from_secs(5)));
        let mut seen = 0;
        for (_, c) in w.physics.colliders.iter() {
            assert_eq!(c.friction_combine_rule(), CoefficientCombineRule::Multiply);
            assert_eq!(
                c.restitution_combine_rule(),
                CoefficientCombineRule::Multiply
            );
            let near = |a: f32, b: f32| (a - b).abs() < 1e-6;
            if near(c.friction(), 0.8) {
                assert!(near(c.restitution(), 0.5));
                let com = c.mass_properties().local_com;
                assert!(
                    (com.x - 0.1).abs() < 1e-5 && (com.z - 0.05).abs() < 1e-5,
                    "{com:?}"
                );
                assert!((c.mass() - 5.0).abs() < 1e-3, "{}", c.mass());
                seen += 1;
            } else {
                assert!(near(c.friction(), 0.6) && near(c.restitution(), 0.3));
                seen += 1;
            }
        }
        assert_eq!(seen, 2);
    }

    #[test]
    fn a_slow_slide_goes_on_but_a_body_that_stays_in_place_sleeps() {
        let mut w = world();
        // No gravity, no damping: nothing slows them but the settling rule.
        w.add_reference(1, "meshes/drifter.nif", at(0.0, 0.0, 500.0));
        w.add_reference(2, "meshes/drifter.nif", at(0.0, 1000.0, 500.0));
        w.add_reference(3, "meshes/drifter.nif", at(0.0, 2000.0, 500.0));
        assert!(w.settle(Duration::from_secs(5)));
        let handles: Vec<(u64, ColliderHandle)> = w
            .physics
            .colliders
            .iter()
            .filter_map(|(h, c)| Some((u64::try_from(c.user_data).ok()?, h)))
            .collect();
        let at_speed = |w: &mut CollisionWorld, key: u64, v: f32| {
            let h = handles.iter().find(|(k, _)| *k == key).unwrap().1;
            // Gain up to `v` (the 5 kg body against the 80 kg pusher).
            w.push(h, Vector::new(1.0, 0.0, 0.0), v / 0.94, 80.0, None);
        };
        // A slow slide (slower than the settling speed, but going
        // somewhere), a fast one, and a creep that stays within
        // SETTLE_DISTANCE for SETTLE_STEPS.
        at_speed(&mut w, 1, 0.2);
        at_speed(&mut w, 2, 2.0);
        at_speed(&mut w, 3, 0.005);
        steps(&mut w, 3 * 60);
        assert_eq!(
            w.stats().active_bodies,
            2,
            "the creep sleeps, the slides go on"
        );
        steps(&mut w, 2 * 60);
        assert_eq!(w.stats().active_bodies, 2);
        let ups = w.take_pose_updates(1.0);
        let asleep = |k: u64| ups.iter().find(|u| u.key == k).map(|u| u.asleep);
        assert_eq!(asleep(1), Some(false), "a slow slide is not frozen");
        assert_eq!(asleep(2), Some(false));
        assert_eq!(asleep(3), Some(true));
        let slid = ups.iter().find(|u| u.key == 1).unwrap().position.x;
        assert!(slid > to_game(0.2 * 4.5), "{slid}");
        // Slow for SLOW_SETTLE_STEPS: a creep that never ends sleeps.
        steps(&mut w, 6 * 60);
        let ups = w.take_pose_updates(1.0);
        assert!(
            ups.iter().any(|u| u.key == 1 && u.asleep),
            "the slow one sleeps at last"
        );
    }

    #[test]
    fn a_body_removed_before_it_was_announced_is_not_reported() {
        let mut w = world();
        w.add_reference(3, "meshes/clutter.nif", at(0.0, 0.0, 200.0));
        w.add_instance("meshes/clutter.nif", at(500.0, 0.0, 200.0));
        assert!(w.settle(Duration::from_secs(5)));
        assert!(w.remove_references(&[3]).is_empty());
        assert!(w.retain_instances(|_, _, _| false).is_empty());
        assert!(w.take_promoted().is_empty());
        assert_eq!(w.stats().bodies, 0);
    }

    #[test]
    fn removing_a_body_reports_it() {
        let mut w = world();
        w.add_reference(3, "meshes/clutter.nif", at(0.0, 0.0, 200.0));
        assert!(w.settle(Duration::from_secs(5)));
        // Still as placed: nothing drawn for it but the instance.
        assert!(w.activate(3));
        assert_eq!(w.take_promoted().len(), 1);
        assert_eq!(w.remove_references(&[3]), vec![3]);
        assert_eq!(w.stats().bodies, 0);
        assert_eq!(w.stats().colliders, 0);
        steps(&mut w, 2);
        assert!(w.take_pose_updates(1.0).is_empty());
    }

    /// A `STAT`'s reference stands where it is placed (the logs of the
    /// mine's steps): its model's moving body is a fixed shape that
    /// nothing wakes, pushes or restores.
    #[test]
    fn a_static_with_a_moving_body_stands_where_it_is_placed() {
        let mut w = world();
        floor(&mut w);
        w.add_reference(3, "meshes/clutter.nif", at(0.0, 0.0, 200.0));
        assert!(w.settle(Duration::from_secs(5)));
        assert!(w.activate(3));
        steps(&mut w, 5);
        let pushed = w.body_states();
        assert_eq!(pushed.len(), 1);

        let mut w = world();
        floor(&mut w);
        w.add_static_reference(3, "meshes/clutter.nif", at(0.0, 0.0, 200.0));
        w.add_static_instance("meshes/clutter.nif", at(500.0, 0.0, 200.0));
        // A save made while it could be pushed.
        w.restore_bodies(pushed);
        assert!(w.settle(Duration::from_secs(5)));
        steps(&mut w, 30);
        assert_eq!(w.stats().bodies, 0);
        assert!(!w.activate(3));
        assert!(w.body_states().is_empty());
        assert!(w.take_pose_updates(1.0).is_empty());
        for x in [0.0, 500.0] {
            let down = w.world_ray(Vec3::new(x, 0.0, 400.0), Vec3::NEG_Z, 1000.0);
            let z = down.map(|d| 400.0 - d);
            assert!(z.is_some_and(|z| z > 190.0), "{x}: {z:?}");
        }
    }

    #[test]
    fn a_pushed_body_gains_speed_along_the_push() {
        let mut w = world();
        floor(&mut w);
        w.add_reference(3, "meshes/clutter.nif", at(0.0, 0.0, 18.0));
        assert!(w.settle(Duration::from_secs(5)));
        steps(&mut w, 30);
        let collider = w
            .physics
            .colliders
            .iter()
            .find(|(_, c)| c.parent().is_some())
            .map(|(h, _)| h)
            .unwrap();
        // Walking speed of the player, 80 units/s, in Havok units.
        let speed = to_havok(80.0);
        w.push(collider, Vector::new(1.0, 0.0, 0.0), speed, 80.0, None);
        steps(&mut w, 2);
        let v = w
            .physics
            .bodies
            .iter()
            .map(|(_, b)| b.linvel().x)
            .next()
            .unwrap();
        assert!(v > 0.0 && v <= speed + 1e-3, "{v}");
        // Pushing a body already moving that fast adds nothing.
        w.push(collider, Vector::new(1.0, 0.0, 0.0), 0.0, 80.0, None);
        // A fixed collider cannot be pushed.
        let fixed = w.insert_shape(SharedShape::ball(0.5), Vec3::new(500.0, 0.0, 0.0));
        w.push(fixed, Vector::new(1.0, 0.0, 0.0), speed, 80.0, None);
    }

    #[test]
    fn over_the_after_step_bound_the_cap_still_holds() {
        let mut w = world();
        w.after_step_bodies = 32;
        w.set_max_active(4);
        for k in 1..=40u64 {
            w.add_reference(k, "meshes/drifter.nif", at(0.0, 100.0 * k as f32, 500.0));
        }
        assert!(w.settle(Duration::from_secs(5)));
        let colliders: Vec<ColliderHandle> = (1..=40u64)
            .map(|k| w.entries[w.by_key[&k]].body_colliders[0])
            .collect();
        for c in colliders {
            // Slow: idle for the cap, but not settled in place for a while.
            w.push(c, Vector::new(1.0, 0.0, 0.0), 0.2 / 0.94, 80.0, None);
        }
        steps(&mut w, 120);
        assert!(w.stats().active_bodies <= 4, "{}", w.stats().active_bodies);
    }

    #[test]
    fn a_kick_sets_a_placed_bodys_velocity() {
        let mut w = world();
        w.add_reference(1, "meshes/drifter.nif", at(0.0, 0.0, 500.0));
        assert!(w.settle(Duration::from_secs(5)));
        assert!(!w.kick(2, Vec3::X));
        assert!(w.kick(1, Vec3::new(70.0, 0.0, 0.0)));
        steps(&mut w, 60);
        let x = w.take_pose_updates(1.0)[0].position.x;
        assert!((x - 70.0).abs() < 2.0, "{x}");
    }

    #[test]
    fn a_slow_slide_wakes_the_placed_body_it_runs_into() {
        let mut w = world();
        w.add_reference(1, "meshes/drifter.nif", at(0.0, 0.0, 500.0));
        w.add_reference(2, "meshes/drifter.nif", at(60.0, 0.0, 500.0));
        assert!(w.settle(Duration::from_secs(5)));
        let c = w.entries[w.by_key[&1]].body_colliders[0];
        // 0.2 m/s: slower than the settling speed; 25 units to close.
        w.push(c, Vector::new(1.0, 0.0, 0.0), 0.2 / 0.94, 80.0, None);
        steps(&mut w, 4 * 60);
        let b = &w.physics.bodies[w.bodies[&2].handle];
        assert!(b.is_dynamic(), "woken");
        assert!(b.linvel().x > 0.01, "pushed on: {}", b.linvel().x);
    }

    #[test]
    fn loose_clutter_is_not_the_fixed_ground() {
        let mut w = world();
        floor(&mut w);
        w.add_reference(2, "meshes/clutter.nif", at(0.0, 0.0, 0.0));
        assert!(w.settle(Duration::from_secs(5)));
        // Touched, it is simulated (until then it stands as placed).
        assert!(w.activate(2));
        w.step();
        let from = Vec3::new(0.0, 0.0, 500.0);
        let (all, fixed) = (
            w.ground_below(from, 1000.0),
            w.fixed_ground_below(from, 1000.0),
        );
        assert!(all.is_some_and(|z| z > 1.0), "{all:?}");
        assert!(fixed.is_some_and(|z| z.abs() < 1.0), "{fixed:?}");
    }

    #[test]
    fn a_placed_body_nothing_has_moved_yet_is_not_the_still_ground() {
        let mut w = world();
        floor(&mut w);
        w.add_reference(2, "meshes/clutter.nif", at(0.0, 0.0, 0.0));
        assert!(w.settle(Duration::from_secs(5)));
        w.step();
        let from = Vec3::new(0.0, 0.0, 500.0);
        let z = w.fixed_ground_below(from, 1000.0);
        assert!(z.is_some_and(|z| z > 1.0), "it is there: {z:?}");
        let z = w.still_ground_below(from, 1000.0);
        assert!(z.is_some_and(|z| z.abs() < 1.0), "{z:?}");
    }

    #[test]
    fn a_character_only_box_holds_characters_but_not_clutter() {
        let mut w = world();
        floor(&mut w);
        // A stair-helper ramp: 100 units tall over the floor.
        w.add_reference(1, "primitive:box:200,200,50:31", at(0.0, 0.0, 50.0));
        w.add_reference(2, "meshes/clutter.nif", at(0.0, 0.0, 300.0));
        assert!(w.settle(Duration::from_secs(5)));
        w.step();
        let top = w.ground_below(Vec3::new(150.0, 150.0, 500.0), 1000.0);
        assert!(top.is_some_and(|z| (z - 100.0).abs() < 1.0), "{top:?}");
        assert!(w.activate(2));
        steps(&mut w, 180);
        let z = game_point(w.physics.bodies[w.bodies[&2].handle].translation()).z;
        assert!(z < 30.0, "fell through to the floor: {z}");
    }

    #[test]
    fn a_primitive_trigger_box_senses_without_a_model_file() {
        let mut w = world();
        // A 400 x 200 x 100 unit box on the trigger layer, rotated a
        // quarter turn: its long side runs along y.
        let xf = Mat4::from_rotation_translation(
            Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
            Vec3::new(0.0, 0.0, 50.0),
        );
        w.add_reference(5, "primitive:box:200,100,50:12", xf);
        w.add_reference(6, "primitive:sphere:50:12", at(5000.0, 0.0, 0.0));
        // Not a trigger layer, or malformed: nothing.
        w.add_reference(7, "primitive:box:200,100,50:1", at(9000.0, 0.0, 0.0));
        w.add_reference(8, "primitive:cone:1:12", at(9000.0, 0.0, 0.0));
        assert!(w.settle(Duration::from_secs(5)));
        assert_eq!(w.stats().sensors, 2);
        let ball = SharedShape::ball(0.1);
        let entered = |w: &mut CollisionWorld| -> Vec<u64> {
            let e = w.take_trigger_events();
            e.iter().filter(|e| e.entered).map(|e| e.trigger).collect()
        };
        w.sense(PLAYER, &ball, Vec3::new(0.0, 180.0, 50.0));
        assert_eq!(entered(&mut w), vec![5]);
        w.sense(PLAYER, &ball, Vec3::new(5000.0, 0.0, 20.0));
        assert_eq!(entered(&mut w), vec![6]);
        // Outside the box's short side.
        w.sense(PLAYER, &ball, Vec3::new(180.0, 0.0, 50.0));
        assert!(entered(&mut w).is_empty());
        assert!(w.ground_below(Vec3::new(0.0, 0.0, 500.0), 1000.0).is_none());
    }

    #[test]
    fn occupants_entering_and_leaving_a_trigger_raise_events() {
        let mut w = world();
        w.add_reference(21, "meshes/trigger.nif", at(0.0, 0.0, 0.0));
        assert!(w.settle(Duration::from_secs(5)));
        let capsule = SharedShape::capsule_z(0.4, 0.3);
        let inside = Vec3::new(0.0, 0.0, 30.0);
        let outside = Vec3::new(1000.0, 0.0, 30.0);

        w.sense(PLAYER, &capsule, outside);
        assert!(w.take_trigger_events().is_empty());
        w.sense(PLAYER, &capsule, inside);
        assert_eq!(
            w.take_trigger_events(),
            vec![TriggerEvent {
                trigger: 21,
                occupant: PLAYER,
                entered: true
            }]
        );
        // Staying inside reports nothing more.
        w.sense(PLAYER, &capsule, inside);
        assert!(w.take_trigger_events().is_empty());
        w.sense(PLAYER, &capsule, outside);
        assert_eq!(
            w.take_trigger_events(),
            vec![TriggerEvent {
                trigger: 21,
                occupant: PLAYER,
                entered: false
            }]
        );
    }

    #[test]
    fn a_disabled_or_removed_trigger_stops_reporting() {
        let mut w = world();
        w.add_reference(21, "meshes/trigger.nif", at(0.0, 0.0, 0.0));
        assert!(w.settle(Duration::from_secs(5)));
        let capsule = SharedShape::capsule_z(0.4, 0.3);
        let inside = Vec3::new(0.0, 0.0, 30.0);
        w.set_collision_enabled(21, false);
        w.sense(PLAYER, &capsule, inside);
        assert!(w.take_trigger_events().is_empty());
        w.set_collision_enabled(21, true);
        w.sense(PLAYER, &capsule, inside);
        assert_eq!(w.take_trigger_events().len(), 1);
        // Unloaded with the occupant inside: it leaves (a script counting
        // occupants would never see them go otherwise), once.
        w.remove_references(&[21]);
        assert_eq!(
            w.take_trigger_events(),
            vec![TriggerEvent {
                trigger: 21,
                occupant: PLAYER,
                entered: false
            }]
        );
        w.sense(PLAYER, &capsule, inside);
        assert!(w.take_trigger_events().is_empty());
    }

    #[test]
    fn nothing_is_kept_of_an_occupant_that_is_inside_nothing() {
        let mut w = world();
        w.add_reference(21, "meshes/trigger.nif", at(0.0, 0.0, 0.0));
        assert!(w.settle(Duration::from_secs(5)));
        let capsule = SharedShape::capsule_z(0.4, 0.3);
        let inside = Vec3::new(0.0, 0.0, 30.0);
        let outside = Vec3::new(1000.0, 0.0, 30.0);
        w.sense(50, &capsule, outside);
        w.sense(51, &capsule, inside);
        w.sense(51, &capsule, outside);
        assert!(w.inside.is_empty(), "{:?}", w.inside);
        w.sense(51, &capsule, inside);
        w.remove_references(&[21]);
        assert!(w.inside.is_empty(), "{:?}", w.inside);
        assert_eq!(w.take_trigger_events().len(), 4);
    }

    #[test]
    fn an_occupant_that_stops_being_sensed_leaves_everything() {
        let mut w = world();
        w.add_reference(21, "meshes/trigger.nif", at(0.0, 0.0, 0.0));
        assert!(w.settle(Duration::from_secs(5)));
        let capsule = SharedShape::capsule_z(0.4, 0.3);
        w.sense(PLAYER, &capsule, Vec3::new(0.0, 0.0, 30.0));
        assert_eq!(w.take_trigger_events().len(), 1);
        w.leave_all(PLAYER);
        assert_eq!(
            w.take_trigger_events(),
            vec![TriggerEvent {
                trigger: 21,
                occupant: PLAYER,
                entered: false
            }]
        );
        // Nothing left to leave.
        w.leave_all(PLAYER);
        assert!(w.take_trigger_events().is_empty());
    }

    #[test]
    fn rays_hit_the_collision_of_an_instance_by_key() {
        let mut w = world();
        w.add_reference(1, "meshes/box.nif", at(0.0, 0.0, 0.0));
        w.add_reference(2, "meshes/trigger.nif", at(500.0, 0.0, 0.0));
        w.add_reference(3, "meshes/missing.nif", at(900.0, 0.0, 0.0));
        // Not built yet: nothing to pick against.
        assert_eq!(
            w.ray_hit(1, Vec3::new(0.0, 0.0, 500.0), -Vec3::Z, 1000.0),
            None
        );
        assert!(w.settle(Duration::from_secs(5)));
        let down = -Vec3::Z * 3.0; // need not be normalised
        let t = w.ray_hit(1, Vec3::new(0.0, 0.0, 500.0), down, 1000.0);
        let t = t.unwrap().unwrap();
        assert!((t - (500.0 - crate::HAVOK_SCALE)).abs() < 0.2, "{t}");
        // A miss, and out of reach.
        assert_eq!(
            w.ray_hit(1, Vec3::new(300.0, 0.0, 500.0), down, 1000.0),
            Some(None)
        );
        assert_eq!(
            w.ray_hit(1, Vec3::new(0.0, 0.0, 500.0), down, 100.0),
            Some(None)
        );
        // Triggers, failed models and unknown keys have no collision to
        // pick against.
        assert_eq!(
            w.ray_hit(2, Vec3::new(500.0, 0.0, 500.0), down, 1000.0),
            None
        );
        assert_eq!(
            w.ray_hit(3, Vec3::new(900.0, 0.0, 500.0), down, 1000.0),
            None
        );
        assert_eq!(w.ray_hit(99, Vec3::ZERO, down, 1000.0), None);
        // An open door is still there to be picked.
        w.set_collision_enabled(1, false);
        let open = w.ray_hit(1, Vec3::new(0.0, 0.0, 500.0), down, 1000.0);
        assert!(open.unwrap().is_some());
    }

    #[test]
    fn rays_follow_a_simulated_body() {
        let mut w = world();
        floor(&mut w);
        w.add_reference(3, "meshes/clutter.nif", at(0.0, 0.0, 300.0));
        assert!(w.settle(Duration::from_secs(5)));
        let from = Vec3::new(0.0, 0.0, 600.0);
        let before = w.ray_hit(3, from, -Vec3::Z, 1000.0).unwrap().unwrap();
        wake_all(&mut w);
        steps(&mut w, 60 * 4);
        let after = w.ray_hit(3, from, -Vec3::Z, 1000.0).unwrap().unwrap();
        // The cube fell by about 2.8 m: its top is farther away.
        assert!(after > before + 150.0, "{before} {after}");
    }

    #[test]
    fn a_ray_through_the_world_stops_at_the_first_solid_thing() {
        let mut w = world();
        floor(&mut w);
        assert!(w.settle(Duration::from_secs(5)));
        // The floor's top is at z = 0.
        let from = Vec3::new(10.0, 20.0, 300.0);
        let d = w
            .world_ray(from, -Vec3::Z * 7.0, 1000.0)
            .expect("the floor");
        assert!((d - 300.0).abs() < 1.0, "{d}");
        // Slanted: the distance is along the ray.
        let dir = Vec3::new(1.0, 0.0, -1.0);
        let d = w.world_ray(from, dir, 1000.0).expect("the floor");
        assert!((d - 300.0 * 2f32.sqrt()).abs() < 1.5, "{d}");
        // Too short, away from it, or no direction at all: nothing.
        assert_eq!(w.world_ray(from, -Vec3::Z, 250.0), None);
        assert_eq!(w.world_ray(from, Vec3::Z, 1000.0), None);
        assert_eq!(w.world_ray(from, Vec3::ZERO, 1000.0), None);
        assert_eq!(w.world_ray(from, Vec3::NAN, 1000.0), None);
    }

    #[test]
    fn a_ray_past_one_instance_is_stopped_by_the_others() {
        let mut w = world();
        floor(&mut w);
        w.add_reference(3, "meshes/clutter.nif", at(0.0, 0.0, 300.0));
        assert!(w.settle(Duration::from_secs(5)));
        steps(&mut w, 1);
        let from = Vec3::new(0.0, 0.0, 600.0);
        let cube = w.world_ray(from, -Vec3::Z, 1000.0).expect("the cube");
        let past = (w.world_ray_past(3, from, -Vec3::Z, 1000.0)).expect("the floor");
        assert!((past - 600.0).abs() < 1.0, "{past}");
        // Another's key leaves it standing in the way.
        assert_eq!(w.world_ray_past(4, from, -Vec3::Z, 1000.0), Some(cube));
        // From inside it, as a flame statue set into a wall, it is passed.
        let inside = from - Vec3::Z * (cube + 5.0);
        let out = w.world_ray_past(4, inside, -Vec3::Z, 1000.0);
        let floor = w.world_ray_past(3, inside, -Vec3::Z, 1000.0);
        assert_eq!(out, floor);
        assert!(w.world_ray(inside, -Vec3::Z, 1000.0) < floor);
    }

    #[test]
    fn a_camera_ray_passes_clutter_but_not_what_never_moves() {
        let mut w = world();
        floor(&mut w);
        w.add_reference(3, "meshes/clutter.nif", at(0.0, 0.0, 300.0));
        assert!(w.settle(Duration::from_secs(5)));
        // A world with bodies puts its colliders in the broad phase on
        // its next step.
        steps(&mut w, 1);
        let from = Vec3::new(0.0, 0.0, 600.0);
        let world = w.world_ray(from, -Vec3::Z, 1000.0).expect("the cube");
        assert!(world < 600.0 - 250.0, "the cube's top stops it: {world}");
        let cam = w.camera_ray(from, -Vec3::Z, 1000.0).expect("the floor");
        assert!((cam - 600.0).abs() < 1.0, "clutter does not: {cam}");
        // Also once it is awake.
        wake_all(&mut w);
        let cam = w.camera_ray(from, -Vec3::Z, 1000.0).expect("the floor");
        assert!((cam - 600.0).abs() < 1.0, "{cam}");
        assert_eq!(w.camera_ray(from, Vec3::Z, 1000.0), None);
        assert_eq!(w.camera_ray(from, Vec3::NAN, 1000.0), None);
        // What it met: a floor of no instance has no owner to name.
        assert_eq!(w.fixed_hit(from, -Vec3::Z, 1000.0), None);
        w.add_reference(4, "meshes/box.nif", at(500.0, 0.0, 0.0));
        assert!(w.settle(Duration::from_secs(5)));
        steps(&mut w, 1);
        let hit = w
            .fixed_hit(Vec3::new(500.0, 0.0, 600.0), -Vec3::Z, 1000.0)
            .expect("the box");
        assert_eq!(hit.instance.expect("its owner").1, at(500.0, 0.0, 0.0));
        assert!((hit.normal - Vec3::Z).length() < 1e-3, "{}", hit.normal);
    }

    #[test]
    fn solid_things_are_not_triggers() {
        let mut w = world();
        w.add_reference(1, "meshes/box.nif", at(0.0, 0.0, 0.0));
        assert!(w.settle(Duration::from_secs(5)));
        w.sense(PLAYER, &SharedShape::ball(0.3), Vec3::new(0.0, 0.0, 30.0));
        assert!(w.take_trigger_events().is_empty());
    }

    // --- Constraints ---

    /// A fixed 0.1 m bracket at the model origin and, hanging from it, a
    /// 5 kg board (a capsule from 0.1 m to 0.6 m below the origin), joined
    /// by what `constraint` writes (block 8, the board is block 6, the
    /// bracket block 2). With `free`, a 2 kg box with no constraint as
    /// well, 1 m to the side.
    fn jointed(constraint: impl FnOnce(&mut NifWriter), free: bool) -> Vec<u8> {
        jointed_board(constraint, free, false)
    }

    /// [`jointed`], with a `flat` board: a convex hull with no thickness,
    /// 0.6 m by 0.5 m, and a 0.05 m convex radius (as vanilla sign boards).
    fn jointed_board(constraint: impl FnOnce(&mut NifWriter), free: bool, flat: bool) -> Vec<u8> {
        let mut w = NifWriter::new();
        w.node(if free { &[4, 9] } else { &[4] }, 1, [0.0; 3], 1.0); // 0
        w.collision_object(0, 2); // 1
        w.block("bhkRigidBody", rigid_body(3, 1, [0.0; 3], 0.0, 7)); // 2
        w.box_shape([0.05, 0.05, 0.05], 0.0); // 3
        w.node(&[], 5, [0.0; 3], 1.0); // 4
        w.collision_object(4, 6); // 5
        let board = Body {
            constrained: true,
            center: [0.0, 0.0, -0.35],
            ..Body::new(7, 4, 5.0, 1)
        };
        w.block("bhkRigidBody", board.bytes()); // 6
        if flat {
            let board = [
                [-0.3, 0.0, -0.1],
                [0.3, 0.0, -0.1],
                [0.3, 0.0, -0.6],
                [-0.3, 0.0, -0.6],
            ];
            w.convex_vertices(&board, 0.05); // 7
        } else {
            w.capsule([0.0, 0.0, -0.1], [0.0, 0.0, -0.6], 0.05); // 7
        }
        constraint(&mut w); // 8
        if free {
            w.node(&[], 10, [crate::HAVOK_SCALE, 0.0, 0.0], 1.0); // 9
            w.collision_object(9, 11); // 10
            w.block("bhkRigidBody", Body::new(12, 4, 2.0, 1).bytes()); // 11
            w.box_shape_of([0.1, 0.1, 0.1], 0.0, WOOD); // 12
        }
        w.bytes()
    }

    const X: [f32; 3] = [1.0, 0.0, 0.0];
    const DOWN: [f32; 3] = [0.0, 0.0, -1.0];
    const O: [f32; 3] = [0.0; 3];

    fn jointed_model(name: &str) -> Option<Vec<u8>> {
        let hinge = |w: &mut NifWriter| {
            w.limited_hinge(6, 2, X, DOWN, O, O, [-1.0, 1.0], 0.0);
        };
        Some(match name {
            "meshes/hinge.nif" => jointed(hinge, false),
            "meshes/mixed.nif" => jointed(hinge, true),
            "meshes/flat.nif" => jointed_board(hinge, false, true),
            "meshes/ball.nif" => jointed(
                |w| {
                    w.ball_and_socket(6, 2, O, O);
                },
                false,
            ),
            "meshes/ragdoll.nif" => jointed(
                |w| {
                    w.ragdoll(6, 2, DOWN, X, O, 0.5);
                },
                false,
            ),
            "meshes/spring.nif" => jointed(
                |w| {
                    w.stiff_spring(6, 2, [0.0, 0.0, -0.1], [0.0, 0.0, 0.2], 0.3);
                },
                false,
            ),
            "meshes/breaks.nif" => jointed(
                |w| {
                    w.breakable_hinge(6, 2, X, DOWN, O, 1.0);
                },
                false,
            ),
            "meshes/holds.nif" => jointed(
                |w| {
                    w.breakable_hinge(6, 2, X, DOWN, O, 1e6);
                },
                false,
            ),
            _ => return None,
        })
    }

    /// A jointed model placed at game z 500, woken, its board kicked.
    fn hung(model: &str, kick: Vector) -> CollisionWorld {
        let mut w = world();
        w.add_reference(1, model, at(0.0, 0.0, 500.0));
        assert!(w.settle(Duration::from_secs(5)));
        assert!(w.activate(1));
        let h = w.bodies[&1].handle;
        w.physics.bodies.get_mut(h).unwrap().set_linvel(kick, true);
        w
    }

    /// Where the board's point `local` (Havok, model space at rest) is.
    fn board_point(w: &CollisionWorld, local: Vec3) -> Vec3 {
        let b = &w.physics.bodies[w.bodies[&1].handle];
        let t = b.translation();
        Vec3::new(t.x, t.y, t.z) + quat_of(b.rotation()) * local
    }

    fn board_turn(w: &CollisionWorld) -> Quat {
        quat_of(w.physics.bodies[w.bodies[&1].handle].rotation())
    }

    /// The hinge (the model origin) in the world, Havok units.
    fn hook() -> Vec3 {
        Vec3::new(0.0, 0.0, to_havok(500.0))
    }

    #[test]
    fn a_hanging_sign_swings_on_its_hinge_within_its_limits_and_stays_on() {
        let mut w = hung("meshes/hinge.nif", Vector::new(0.0, 6.0, 0.0));
        let (mut most, mut drift) = (0.0f32, 0.0f32);
        for _ in 0..240 {
            w.step();
            let (axis, angle) = board_turn(&w).to_axis_angle();
            most = most.max(angle);
            if angle > 0.05 {
                assert!(axis.x.abs() > 0.95, "turns about the hinge only: {axis:?}");
            }
            drift = drift.max(board_point(&w, Vec3::ZERO).distance(hook()));
        }
        assert!(most > 0.3, "it swings: {most}");
        assert!(most < 1.15, "within its limits: {most}");
        assert!(drift < 0.03, "stays on its hook: {drift}");
        // The bracket never moves and is drawn as the fixed rest.
        let ups = w.take_pose_updates(1.0);
        let rest = ups
            .iter()
            .find(|u| u.draw == draw_id(1, REST_PART))
            .unwrap();
        assert!(rest.asleep && rest.key == 1);
        assert_eq!(&*rest.model, "meshes/hinge.nif|-|4");
        let board = ups.iter().find(|u| u.draw == 1).unwrap();
        assert_eq!(&*board.model, "meshes/hinge.nif|4|4");
        assert_eq!(w.take_promoted().len(), 1);
    }

    #[test]
    fn a_flat_sign_board_with_a_convex_radius_is_a_body_and_swings() {
        let mut w = hung("meshes/flat.nif", Vector::new(0.0, 4.0, 0.0));
        let e = &w.entries[w.by_key[&1]];
        assert_eq!(e.bodies.len(), 1, "the board is a body");
        let mass = w.physics.bodies[e.bodies[0]].mass();
        assert!((mass - 5.0).abs() < 0.05, "authored mass: {mass}");
        let mut most = 0.0f32;
        for _ in 0..120 {
            w.step();
            most = most.max(board_turn(&w).to_axis_angle().1);
        }
        assert!(most > 0.2, "it swings: {most}");
        assert!(board_point(&w, Vec3::ZERO).distance(hook()) < 0.03);
    }

    /// Steps the kicked sign `w` until its board sleeps (at most `secs`):
    /// how far it swung and how far from its rest it went to sleep.
    fn swing_to_sleep(w: &mut CollisionWorld, secs: u32) -> (f32, Option<f32>) {
        let h = w.bodies[&1].handle;
        let mut most = 0.0f32;
        for _ in 0..secs * 60 {
            w.step();
            most = most.max(board_turn(w).to_axis_angle().1);
            if w.physics.bodies[h].is_sleeping() {
                return (most, Some(board_turn(w).to_axis_angle().1));
            }
        }
        (most, None)
    }

    #[test]
    fn a_gently_swinging_sign_sleeps_only_back_at_rest() {
        let mut w = hung("meshes/hinge.nif", Vector::new(0.0, 0.3, 0.0));
        let (most, asleep) = swing_to_sleep(&mut w, 180);
        assert!(most > 0.05, "it swings: {most}");
        let off = asleep.expect("it settles");
        assert!(off < 0.03, "asleep mid-swing, {off} rad from rest");
    }

    #[test]
    fn a_swinging_sign_is_damped_only_once_its_swing_is_small() {
        let mut w = hung("meshes/hinge.nif", Vector::new(0.0, 6.0, 0.0));
        // The largest turn of the last second, when the damping comes on.
        let mut recent = std::collections::VecDeque::new();
        let mut swing_when_calmed = None;
        for _ in 0..180 * 60 {
            w.step();
            recent.push_back(board_turn(&w).to_axis_angle().1);
            if recent.len() > 60 {
                recent.pop_front();
            }
            if w.bodies[&1].calmed {
                swing_when_calmed = Some(recent.iter().copied().fold(0.0f32, f32::max));
                break;
            }
        }
        let swing = swing_when_calmed.expect("calmed in the end");
        assert!(swing < 0.08, "damped mid-swing, swinging {swing} rad");
    }

    #[test]
    fn a_hard_swinging_sign_sleeps_only_back_at_rest() {
        let mut w = hung("meshes/hinge.nif", Vector::new(0.0, 6.0, 0.0));
        let (most, asleep) = swing_to_sleep(&mut w, 180);
        assert!(most > 0.3, "it swings: {most}");
        let off = asleep.expect("it settles");
        assert!(off < 0.03, "asleep mid-swing, {off} rad from rest");
    }

    #[test]
    fn a_ball_joint_swings_every_way_and_holds_its_pivot() {
        let mut w = hung("meshes/ball.nif", Vector::new(2.0, 3.0, 0.0));
        let mut drift = 0.0f32;
        for _ in 0..120 {
            w.step();
            drift = drift.max(board_point(&w, Vec3::ZERO).distance(hook()));
        }
        let tip = board_point(&w, Vec3::new(0.0, 0.0, -0.6)) - hook();
        assert!(drift < 0.03, "{drift}");
        assert!(tip.x.abs() > 0.01 && tip.y.abs() > 0.01, "{tip:?}");
    }

    #[test]
    fn a_ragdoll_joint_keeps_within_its_cone() {
        let mut w = hung("meshes/ragdoll.nif", Vector::new(0.0, 8.0, 0.0));
        let mut most = 0.0f32;
        for _ in 0..180 {
            w.step();
            let down = board_turn(&w) * Vec3::NEG_Z;
            most = most.max(down.angle_between(Vec3::NEG_Z));
        }
        assert!(most > 0.2, "it swings: {most}");
        assert!(most < 0.65, "within the 0.5 rad cone: {most}");
        assert!(board_point(&w, Vec3::ZERO).distance(hook()) < 0.03);
    }

    #[test]
    fn a_stiff_spring_keeps_its_length() {
        let mut w = hung("meshes/spring.nif", Vector::new(3.0, 0.0, 0.0));
        let top = hook() + Vec3::new(0.0, 0.0, 0.2);
        for _ in 0..180 {
            w.step();
            let d = board_point(&w, Vec3::new(0.0, 0.0, -0.1)).distance(top);
            assert!((d - 0.3).abs() < 0.03, "{d}");
        }
    }

    #[test]
    fn a_breakable_joint_breaks_past_its_threshold_only() {
        let mut w = hung("meshes/breaks.nif", Vector::ZERO);
        steps(&mut w, 60);
        assert!(board_point(&w, Vec3::ZERO).z < hook().z - 1.0, "fell off");
        assert!(w.breakers.is_empty() && w.entries[0].joints.is_empty());

        let mut w = hung("meshes/holds.nif", Vector::ZERO);
        steps(&mut w, 60);
        assert!(board_point(&w, Vec3::ZERO).distance(hook()) < 0.03);
        assert_eq!(w.breakers.len(), 1);
        // Removing the instance removes its joints.
        w.remove_references(&[1]);
        assert!(w.breakers.is_empty());
        assert_eq!(w.physics.impulse_joints.len(), 0);
    }

    #[test]
    fn a_model_with_jointed_and_free_bodies_has_no_fixed_ghost_of_them() {
        let mut w = world();
        w.add_reference(1, "meshes/mixed.nif", at(0.0, 0.0, 500.0));
        assert!(w.settle(Duration::from_secs(5)));
        let mine = w
            .physics
            .colliders
            .iter()
            .filter(|(_, c)| u64::try_from(c.user_data).is_ok_and(|k| instance_of(k) == 1))
            .count();
        // The bracket, the board, the free box: one collider each.
        assert_eq!(mine, 3);
        assert_eq!(w.entries[0].bodies.len(), 2);
        assert_eq!(w.entries[0].handles.len(), 1, "only the bracket is fixed");
        wake_all(&mut w);
        steps(&mut w, 60);
        // The free box falls; the board stays on its hook.
        let free = &w.physics.bodies[w.bodies[&draw_id(1, 1)].handle];
        assert!(free.translation().z < to_havok(500.0) - 1.0);
        assert!(board_point(&w, Vec3::ZERO).distance(hook()) < 0.03);
    }

    #[test]
    fn a_later_body_of_a_model_names_its_material_too() {
        let mut w = world();
        w.add_reference(1, "meshes/mixed.nif", at(0.0, 0.0, 500.0));
        assert!(w.settle(Duration::from_secs(5)));
        w.step();
        // The free box, a metre to the side, is the second body.
        let above = Vec3::new(crate::HAVOK_SCALE, 0.0, 600.0);
        let hit = w.strike_ray(above, Vec3::NEG_Z, 200.0).expect("the box");
        assert_eq!(
            w.physics.colliders[hit.collider].parent(),
            Some(w.entries[0].bodies[1])
        );
        assert_eq!(hit.material, Some(WOOD));
    }

    // --- Waking ---

    #[test]
    fn a_fast_drop_onto_a_placed_body_wakes_it() {
        let mut w = world();
        floor(&mut w);
        w.add_reference(1, "meshes/clutter.nif", at(0.0, 0.0, 400.0));
        w.add_reference(2, "meshes/clutter.nif", at(0.0, 0.0, 17.5));
        assert!(w.settle(Duration::from_secs(5)));
        assert!(w.activate(1));
        // 15 m/s: about 17.5 units a step, past WAKE_DEPTH + WAKE_MARGIN.
        let h = w.bodies[&1].handle;
        w.physics
            .bodies
            .get_mut(h)
            .unwrap()
            .set_linvel(Vector::new(0.0, 0.0, -15.0), true);
        // It must be awake for the step the two first touch in (waking it a
        // step later is the fixed body the mover already bounced off).
        let (mut woke, mut touched) = (None, None);
        for n in 0..60 {
            w.step();
            if woke.is_none() && w.physics.bodies[w.bodies[&2].handle].is_dynamic() {
                woke = Some(n);
            }
            let a = w.physics.bodies[w.bodies[&1].handle].translation().z;
            let b = w.physics.bodies[w.bodies[&2].handle].translation().z;
            assert!(a > b, "fell through it");
            if touched.is_none() && a - b < 0.5 + 0.02 {
                touched = Some(n);
            }
        }
        let (woke, touched) = (woke.unwrap(), touched.unwrap());
        assert!(woke <= touched, "woke at {woke}, touched at {touched}");
    }

    #[test]
    fn a_body_floating_a_little_above_a_moving_one_falls() {
        let mut w = world();
        floor(&mut w);
        // The lower cube rests on the floor (top at 35); the upper one was
        // placed 5 units above it.
        w.add_reference(1, "meshes/clutter.nif", at(0.0, 0.0, 17.5));
        w.add_reference(2, "meshes/clutter.nif", at(0.0, 0.0, 57.5));
        assert!(w.settle(Duration::from_secs(5)));
        push_key(&mut w, 1, Vector::new(1.0, 0.0, 0.0), 2.0);
        steps(&mut w, 30);
        assert!(w.physics.bodies[w.bodies[&2].handle].is_dynamic());
    }

    #[test]
    fn activate_all_is_spread_over_steps_nearest_first() {
        let mut w = world();
        for i in 0..40u64 {
            w.add_reference(
                i + 1,
                "meshes/drifter.nif",
                at(100.0 * i as f32, 0.0, 500.0),
            );
        }
        assert!(w.settle(Duration::from_secs(5)));
        w.set_focus(Vec3::new(3900.0, 0.0, 500.0));
        w.activate_all();
        let dynamic = |w: &CollisionWorld| {
            (1..=40u64)
                .filter(|k| w.physics.bodies[w.bodies[k].handle].is_dynamic())
                .collect::<Vec<_>>()
        };
        assert!(dynamic(&w).is_empty());
        w.step();
        let first = dynamic(&w);
        assert_eq!(first.len(), ACTIVATIONS_PER_STEP);
        assert!(
            first.iter().all(|&k| k > 40 - ACTIVATIONS_PER_STEP as u64),
            "{first:?}"
        );
        steps(&mut w, 2);
        assert_eq!(dynamic(&w).len(), 40);
    }

    #[test]
    fn a_push_off_the_centre_spins_the_body() {
        let mut w = world();
        w.add_reference(1, "meshes/drifter.nif", at(0.0, 0.0, 500.0));
        w.add_reference(2, "meshes/drifter.nif", at(0.0, 1000.0, 500.0));
        assert!(w.settle(Duration::from_secs(5)));
        let collider = |w: &CollisionWorld, k: u64| w.entries[w.by_key[&k]].body_colliders[0];
        let (c1, c2) = (collider(&w, 1), collider(&w, 2));
        let centre1 = havok_point(Vec3::new(0.0, 0.0, 500.0));
        let centre2 = havok_point(Vec3::new(0.0, 1000.0, 500.0));
        // On the -x face, near its top edge.
        let edge = centre1 + Vector::new(-0.25, 0.0, 0.2);
        w.push(c1, Vector::new(1.0, 0.0, 0.0), 1.0, 80.0, Some(edge));
        w.push(c2, Vector::new(1.0, 0.0, 0.0), 1.0, 80.0, Some(centre2));
        w.step();
        let spin = |k: u64| w.physics.bodies[w.bodies[&k].handle].angvel().length();
        assert!(spin(1) > 0.5, "{}", spin(1));
        assert!(spin(2) < 1e-3, "{}", spin(2));
    }
}
