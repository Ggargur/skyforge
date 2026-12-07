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
//!     construction info. A dynamic body with constraints (hanging signs,
//!     hanging game, impaled corpses, cart wheels: in vanilla about 1600
//!     bodies) is a fixed collider at its rest pose instead, because
//!     constraints are parsed but not simulated yet and a free body would
//!     drop off its hook;
//!   - parts on trigger layers (`COLL` `GNAM` bit 0) and phantoms become a
//!     sensor volume that reports the player entering and leaving;
//!   - parts flagged "no collision" (`0x40` of the filter flags; `0x80` is
//!     a linked group and collides) and parts on layers the character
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
//! Simulated bodies are bounded softly: above [`world::MAX_ACTIVE_BODIES`]
//! awake, the slow ones farthest from the player are put to sleep, but a
//! body that moves is never frozen (it would hang in mid-air), so the count
//! passes the bound while many bodies are knocked about and comes back as they
//! settle. Placed bodies start fixed, at their placed pose, and become
//! dynamic (wake) when something moves them: a push
//! ([`world::CollisionWorld::push`], the character walking into one), an
//! explicit [`world::CollisionWorld::activate`] (the call for an arrow, a
//! spell or an activation by the player, which the game does not make
//! yet), or an awake body that touches one. A moving body wakes what it
//! is about to touch, and what rests on a body wakes when that body is
//! awake and moving (one hop a step, so a pile wakes outward); items
//! placed deep inside one another (more than [`world::WAKE_DEPTH`]) are
//! not woken by that overlap. A body that falls [`world::FALL_LIMIT`]
//! below its placed pose with nothing under it goes back there.
//! Bodies fall asleep when at rest (rapier's rule, and
//! [`world::SETTLE_STEPS`] for the ones that never quite stop). Fixed
//! surfaces and bodies combine friction and restitution by product, as
//! Havok does. Their poses go out with interpolation
//! ([`world::CollisionWorld::take_pose_updates`]) so the game can draw them
//! and tell the script runtime where they are. Bodies are inserted in the
//! order they were added when the world is settled ([`world::CollisionWorld::settle`]),
//! so headless runs repeat exactly.
//!
//! # Doors
//!
//! A door's collision follows its open state
//! ([`world::CollisionWorld::set_collision_enabled`]): while it is open the
//! closed collision is removed (the animated pose is not simulated).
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
//! - Constraints (hinges, ropes): bodies with them are fixed.
//! - Primitive trigger references (`XPRM` boxes of a reference) are not
//!   sensor volumes; only models' own trigger shapes are.
//! - Triggers sense the player only; dynamic bodies and actors do not
//!   enter them.
//! - Pushes do not spin bodies (the impulse acts at the centre of mass).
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
//! - the settling rule ([`world::SETTLE_STEPS`], [`world::SETTLE_DISTANCE`]);
//! - the friction and restitution of terrain (the vanilla defaults) and the
//!   mean of a model's fixed parts for its fixed colliders;
//! - the inertia of a body comes from its shape at uniform density, around
//!   the authored centre of mass (the NIF's inertia tensor is not used).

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
    ANONYMOUS, CollisionWorld, FixedStep, GroundHit, HitSurface, PLAYER, PoseUpdate, Promoted,
    STEP, TriggerEvent, WorldStats,
};
