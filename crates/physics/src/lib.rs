//! `sky-physics`: the collision world and the player character controller.
//!
//! # Engine
//!
//! [rapier3d](https://rapier.rs) 0.36 (pure Rust, maintained, Apache-2.0):
//! fixed and dynamic bodies, triangle meshes with a BVH, convex hulls,
//! compounds and a kinematic character controller with autostep, slope
//! limits and ground snapping, which is what the player needs. Writing our
//! own would mean re-deriving all of that; the other Rust options
//! (`avian`, `bevy_rapier`) are tied to Bevy.
//!
//! # Units
//!
//! The world runs in Havok units (metres) like the original, see
//! [`units`]: rapier's tolerances are tuned for metres and NIF collision
//! is stored in them. The public API speaks game units.
//!
//! # What goes in the world
//!
//! - Placed models: each `bhkRigidBody`/`bhkRigidBodyT`/phantom of the
//!   model's NIF ([`collision`]), placed by the reference's transform
//!   (scale included). What a part becomes depends on its layer
//!   ([`layers::Layers::role`]):
//!   - solid parts on layers the character controller collides with become
//!     fixed colliders (statics, architecture, furniture, trees, keyframed
//!     bodies such as doors and traps at their rest pose);
//!   - dynamic parts (mass, dynamic motion type) become one simulated body
//!     per model: clutter the player can push, with the mass, friction,
//!     restitution, damping, gravity factor and centre of mass of its
//!     construction info;
//!   - a model whose bodies have constraints (hanging signs, cart wheels,
//!     chains) gets one simulated body per `bhkRigidBody` instead, held by
//!     rapier joints built from the constraints ([`collision::Joint`]:
//!     ball-and-socket, hinge and limited hinge, ragdoll, prismatic, stiff
//!     spring and ball chains; malleable and breakable wrappers soften or
//!     break them). Each body is drawn as its part of the model and what no
//!     body moves as the fixed rest ([`world::part_model`]). In a skinned model
//!     (hanging game, corpses) the constrained bodies stay fixed, as placed;
//!   - parts on trigger layers (`COLL` `GNAM` bit 0) and phantoms become a
//!     sensor volume that reports the player entering and leaving;
//!   - parts flagged "no collision" (`0x40` of the filter flags; `0x80` is
//!     a linked group and collides) and parts on layers the character
//!     ignores are left out.
//! - Landscape: one triangle mesh per loaded exterior cell from `LAND`
//!   heights, split like the drawn terrain.
//! - Primitive references (`XPRM` boxes and spheres with an `XTRI` layer:
//!   trigger boxes, collision boxes): one part on that layer, from the
//!   model key [`collision::PRIMITIVE_PREFIX`] instead of a file.
//!
//! Every shape is built on worker threads ([`loader`]); the main thread
//! only inserts finished shapes (instances and landscape alike), within a
//! time budget ([`world::CollisionWorld::update`]).
//!
//! # Clutter
//!
//! Simulated bodies are bounded softly: above [`world::MAX_ACTIVE_BODIES`]
//! awake, the slow ones farthest from the player are put to sleep, but a
//! body that moves is never frozen (it would hang in mid-air), so the count
//! passes the bound while many bodies are knocked about and comes back as they
//! settle. Placed bodies start fixed, at their placed pose, and become
//! dynamic (wake) when something moves them: a push
//! ([`world::CollisionWorld::push`], the character walking into one, at
//! the point it touches, so an off-centre push spins it), an explicit
//! [`world::CollisionWorld::activate`] (the call for an arrow, a spell or
//! an activation by the player, which the game does not make yet;
//! [`world::CollisionWorld::activate_all`] spreads a whole room over the
//! next steps), or an awake body that touches one. A moving body wakes
//! what its motion over the step reaches, and what rests on a body (or
//! floats up to [`world::SUPPORT_REACH`] above it) wakes when that body
//! is awake and moving (one hop a step, so a pile wakes outward); items
//! placed deep inside one another (more than [`world::WAKE_DEPTH`]) are
//! not woken by that overlap. A body that falls [`world::FALL_LIMIT`]
//! below its placed pose with nothing under it goes back there.
//! Bodies fall asleep when at rest (rapier's rule, and
//! [`world::SETTLE_STEPS`] in place for the ones that never quite stop; a
//! slow slide goes on). Fixed
//! surfaces and bodies combine friction and restitution by product, as
//! Havok does. Their poses go out with interpolation
//! ([`world::CollisionWorld::take_pose_updates`]) so the game can draw them
//! and tell the script runtime where they are. Bodies are inserted in the
//! order they were added when the world is settled ([`world::CollisionWorld::settle`]),
//! so headless runs repeat exactly.
//!
//! # Doors
//!
//! A door's collision follows how it stands
//! ([`world::CollisionWorld::set_door`]): the leaves of a model that swings
//! are solid where they are drawn, and the rest of it throughout; one
//! without loses its collision while it can be gone through.
//!
//! # Characters
//!
//! Every character (the walking player and each living actor in the loaded
//! cells) owns a capsule in the world ([`world::CollisionWorld::set_actor`],
//! keyed by its reference; the player by [`world::PLAYER`]). Capsules are
//! not simulated (no collision groups) and the world's ground, step and
//! trigger queries ignore them; only character controllers see them
//! ([`world::CollisionWorld::character_queries`], which leaves out the
//! mover's own), so characters slide round each other instead of walking
//! through. A controller with [`player::Player::with_capsule`] carries its
//! capsule along. Capsules do not push dynamic bodies (only the mover's
//! controller does), and overlapping capsules are let apart rather than
//! stuck. A controller set to squeeze ([`player::Player::set_squeeze`],
//! an actor the AI found stuck) walks through other actors' capsules but
//! not the player's ([`world::CollisionWorld::squeeze_queries`]). TODO(unverified): actor capsule size is the player's scaled by the
//! reference scale (not the race's bound).
//!
//! # Triggers
//!
//! The player is sensed while walking. A trigger that goes away with the
//! player inside, or a switch to the free camera, sends the leave
//! ([`world::CollisionWorld::leave_all`]): TODO(unverified) whether the
//! original does, but a script counting occupants would never see them go
//! otherwise.
//!
//! # Not done yet
//!
//! - Skinned models with constraints (hanging game, ragdoll corpses) keep
//!   their constrained bodies fixed: their bones are not simulated.
//! - Constraint motors are not driven (only their friction holds).
//! - Triggers sense the player only; dynamic bodies and actors do not
//!   enter them.
//! - A dynamic body's triangle meshes are simulated as their convex hull.
//!
//! # Unverified
//!
//! Choices no public source settles are marked `TODO(unverified)` where
//! they live:
//!
//! - gravity (Havok's default 9.8 m/s²) in [`world::GRAVITY`];
//! - the capsule radius, step height and steepest slope in
//!   [`player::PlayerConfig`] (the 128-unit height is sourced);
//! - what happens on frames slower than 4 steps
//!   ([`world::MAX_STEPS_PER_FRAME`]): the world slows down;
//! - `bhkNiTriStripsShape` vertex scale; the chunk transform order and the
//!   `error` quantization step of `bhkCompressedMeshShapeData`
//!   (`sky_nif::CompressedMeshData::triangles`);
//! - Havok's convex radius is added around boxes and hulls (as Havok
//!   does), but not around triangle meshes;
//! - the active-body bound ([`world::MAX_ACTIVE_BODIES`]), the fall limit
//!   ([`world::FALL_LIMIT`]) and the character's mass for pushes
//!   ([`player::PlayerConfig::mass`]);
//! - the settling rules ([`world::SETTLE_STEPS`], [`world::SETTLE_DISTANCE`],
//!   [`world::SETTLE_REACH`], [`world::SETTLE_REACH_SPEED`]);
//! - the constraint mapping: limit angle signs, a ragdoll's cone as two
//!   swing limits, friction as a velocity motor, malleable strength as
//!   joint softness and a breakable threshold as a force
//!   ([`world::CollisionWorld::step`]);
//! - the bounds of [`world::SUPPORT_REACH`], [`world::ACTIVATIONS_PER_STEP`]
//!   and [`world::AFTER_STEP_BODIES`];
//! - the friction and restitution of terrain (the vanilla defaults) and the
//!   mean of a model's fixed parts for its fixed colliders;
//! - the inertia of a body comes from its shape at uniform density, around
//!   the authored centre of mass (the NIF's inertia tensor is not used).

pub mod build;
pub mod collision;
mod fall;
mod hull;
pub mod layers;
pub mod loader;
pub mod player;
pub mod units;
pub mod world;

#[cfg(any(test, feature = "testutil"))]
pub mod testutil;

#[cfg(test)]
mod stress;

pub use build::JointShape;
pub use build::Role;
pub use collision::{
    BodyParams, Frame, Joint, JointKind, ModelCollision, Motion, Part, Piece, model_collision,
};
pub use hull::{Hull, HullPart};
pub use layers::{LayerMask, Layers};
pub use loader::{ModelKey, ModelSource};
pub use player::{
    Gait, MAX_DASH, MAX_DASH_TIME, MAX_GAIT_SPEED, MoveInput, Movement, Player, PlayerConfig,
    Speeds, TurnRates,
};
pub use units::HAVOK_SCALE;
pub use world::{
    ANONYMOUS, BodyState, CartRig, CartWheel, CollisionWorld, FixedHit, FixedStep, GroundHit,
    HEAD_NODE, HitSurface, PLAYER, PlacedBone, PoseUpdate, Promoted, RagdollBodyState,
    RagdollState, STEP, Struck, TrapContact, TriggerEvent, WorldStats, capsule_of_bound, head_key,
    placed_pose,
};
