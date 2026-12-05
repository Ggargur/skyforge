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
//! - Placed models: each `bhkRigidBody`/`bhkRigidBodyT` of the model's NIF
//!   ([`collision`]), placed by the reference's transform (scale included).
//!   Parts whose layer the character controller collides with and that are
//!   solid ([`layers`]) become fixed colliders: statics, architecture,
//!   furniture, trees, keyframed bodies (doors, traps) at their rest pose.
//! - Landscape: one triangle mesh per loaded exterior cell from `LAND`
//!   heights, split like the drawn terrain.
//!
//! Every shape is built on worker threads ([`loader`]); the main thread
//! only inserts finished shapes, within a time budget
//! ([`world::CollisionWorld::update`]).
//!
//! # Not done yet
//!
//! - Dynamic clutter (`bhkRigidBody` with mass on the clutter layers) is
//!   left out of the world: the player walks through it instead of
//!   pushing it.
//! - Triggers and phantoms (`L_TRIGGER`, `bhkSimpleShapePhantom`, primitive
//!   trigger references) do not report `OnTriggerEnter`/`OnTriggerLeave`.
//! - Doors keep their closed collision when opened (door animations are
//!   not played).
//! - Activation picks against render triangles, not collision.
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
//!   does), but not around triangle meshes.

pub mod build;
pub mod collision;
pub mod layers;
pub mod loader;
pub mod player;
pub mod units;
pub mod world;

#[cfg(test)]
mod testutil;

pub use collision::{ModelCollision, Motion, Part, Piece, model_collision};
pub use layers::LayerMask;
pub use loader::{ModelKey, ModelSource};
pub use player::{Gait, MoveInput, Movement, Player, PlayerConfig};
pub use units::HAVOK_SCALE;
pub use world::{CollisionWorld, FixedStep, STEP, WorldStats};
