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
//!     restitution, damping and gravity factor of its construction info;
//!   - parts on trigger layers (`COLL` `GNAM` bit 0) and phantoms become a
//!     sensor volume that reports the player entering and leaving;
//!   - parts flagged "no collision" and parts on layers the character
//!     ignores are left out.
//! - Landscape: one triangle mesh per loaded exterior cell from `LAND`
//!   heights, split like the drawn terrain.
//!
//! Every shape is built on worker threads ([`loader`]); the main thread
//! only inserts finished shapes (instances and landscape alike), within a
//! time budget ([`world::CollisionWorld::update`]).
//!
//! # Clutter
//!
//! Simulated bodies are bounded: at most [`world::MAX_ACTIVE_BODIES`] are
//! awake after a step (the farthest from the player sleep first), and
//! bodies farther than [`world::WAKE_RADIUS`] from the player start asleep.
//! Bodies fall asleep when at rest. Their poses go out with interpolation
//! ([`world::CollisionWorld::take_pose_updates`]) so the game can draw them
//! and tell the script runtime where they are.
//!
//! # Doors
//!
//! A door's collision follows its open state
//! ([`world::CollisionWorld::set_collision_enabled`]): while it is open the
//! closed collision is removed (the animated pose is not simulated).
//!
//! # Not done yet
//!
//! - Primitive trigger references (`XPRM` boxes of a reference) are not
//!   sensor volumes; only models' own trigger shapes are.
//! - Triggers sense the player only; dynamic bodies and actors do not
//!   enter them.
//! - Pushes do not spin bodies (the impulse acts at the centre of mass).
//! - A dynamic body's triangle meshes are simulated as their convex hull.
//! - Dynamic bodies' inertia comes from their shape at uniform density,
//!   not from the NIF's inertia tensor.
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
//! - the active-body bound ([`world::MAX_ACTIVE_BODIES`]), the wake radius
//!   ([`world::WAKE_RADIUS`]) and the character's mass for pushes
//!   ([`player::PlayerConfig::mass`]);
//! - the settling rule ([`world::SETTLE_STEPS`]);
//! - bit 7 (`0x80`) of the collision filter flags as "no collision"
//!   (nif.xml's documentation): it also appears on ordinary clutter such
//!   as `meshes/clutter/bucket01.nif`, which therefore has no collision
//!   here.

pub mod build;
pub mod collision;
pub mod layers;
pub mod loader;
pub mod player;
pub mod units;
pub mod world;

#[cfg(any(test, feature = "testutil"))]
pub mod testutil;

pub use build::Role;
pub use collision::{BodyParams, ModelCollision, Motion, Part, Piece, model_collision};
pub use layers::{LayerMask, Layers};
pub use loader::{ModelKey, ModelSource};
pub use player::{Gait, MoveInput, Movement, Player, PlayerConfig, Speeds};
pub use units::HAVOK_SCALE;
pub use world::{
    ANONYMOUS, CollisionWorld, FixedStep, PLAYER, PoseUpdate, Promoted, STEP, TriggerEvent,
    WorldStats,
};
