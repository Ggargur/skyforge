//! `sky-ai`: what makes NPCs move like the original, first slice.
//!
//! - [`navmesh`]: the loaded `NAVM`s joined through their edge links;
//!   A* over triangles and string pulling ([`navmesh::funnel`]).
//! - [`time`] and [`package`]: game time, package schedules (`PSDT`) and
//!   the choice of an actor's package (the first of its `PKID` list whose
//!   schedule and conditions pass), procedures read from the package
//!   template's procedure tree.
//! - [`procedure`]: Sandbox, Travel, Sleep, Eat (stub), Sit/Wait and
//!   Follow as state machines giving move orders.
//! - [`locomotion`]: following a path (corners, arrival, stuck rule,
//!   turning) and the idle/walk/run clip blend by speed.
//! - [`actor`]: the actors and the per-frame tick: capsules through the
//!   collision world near the player, cheaper navmesh movement far away,
//!   a time budget and a cap on path searches per frame, package events.
//!
//! Sources: xEdit's TES5 definitions and UESP for the records
//! (`sky_records::navmesh`, `sky_records::package`), the CK wiki and
//! UESP for package and procedure semantics. Nothing here comes from the
//! original's code; choices no public source settles are marked
//! TODO(unverified) where they live, and listed in each module's docs.
//!
//! Not done yet: behavior graphs (#69), furniture and idle markers, door
//! traversal between cells, combat, dialogue, crowds (actors do not avoid
//! each other), and most procedures beyond the core ones.
//!
//! There is no global state: every actor carries its own random
//! generator, seeded from its reference.

pub mod actor;
pub mod locomotion;
pub mod navmesh;
pub mod package;
pub mod procedure;
pub mod rng;
pub mod time;

pub use actor::{ActorSpec, ActorStats, Ai, AiActor, AiConfig, AiEvent, AiHost, Frame, TickStats};
pub use locomotion::{ClipBlend, GaitBlend, Mover, Steer};
pub use navmesh::{Edge, NavMeshData, NavTri, NavWorld, Path, PathError, PathLimits, TriRef};
pub use package::{Location, Package, PackageLocation, ProcedureKind, Target, select};
pub use procedure::{Activity, MoveStatus, Order, Procedure};
pub use rng::Rng;
pub use time::{GameTime, schedule_allows};
