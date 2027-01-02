//! `sky-ai`: what makes NPCs move like the original, first slice.
//!
//! - [`navmesh`]: the loaded `NAVM`s joined through their edge links;
//!   A* over triangles and string pulling ([`navmesh::funnel`]).
//! - [`time`] and [`package`]: game time, package schedules (`PSDT`) and
//!   the choice of an actor's package (the first of its `PKID` list whose
//!   schedule and conditions pass), procedures read from the package
//!   template's procedure tree.
//!   Branch conditions of the procedure tree pick the branch that runs
//!   ([`package::ProcTree`]).
//! - [`procedure`]: Sandbox, Travel, Sleep, Eat, Sit, UseIdleMarker,
//!   Patrol, Escort, Flee, UseItemAt, Dialogue, Wait and Follow as state
//!   machines giving orders (move, face, hold a furniture pose).
//! - [`furniture`]: beds, chairs, lean and idle markers with their
//!   markers in world space, and who uses which.
//! - [`locomotion`]: following a path (corners, arrival, stuck rule,
//!   turning) and the idle/walk/run clip blend by speed.
//! - [`flight`]: flying creatures: a body that steers in three dimensions
//!   and the phases of a dragon's flight (take-off, flight, hover,
//!   landing) with the graph events that carry them.
//! - [`dragon`]: a dragon's fight in the air and on the ground, by its
//!   combat style's flight data.
//! - [`actor`]: the actors and the per-frame tick: capsules through the
//!   collision world near the player, cheaper navmesh movement far away,
//!   a time budget and a cap on path searches per frame, package events,
//!   walkers stepping around each other ([`actor::avoid`]).
//!
//! Sources: xEdit's TES5 definitions and UESP for the records
//! (`sky_records::navmesh`, `sky_records::package`), the CK wiki and
//! UESP for package and procedure semantics. Nothing here comes from the
//! original's code; choices no public source settles are marked
//! TODO(unverified) where they live, and listed in each module's docs.
//!
//! Not done yet: behavior graphs (#69), furniture enter/exit animations,
//! combat, dialogue beyond walking up to the target, and the procedure
//! details listed in [`procedure`]. Travel between cells is the game's
//! side (`sky_game::live`).
//!
//! There is no global state: every actor carries its own random
//! generator, seeded from its reference.

pub mod act;
pub mod actor;
pub mod dragon;
pub mod flight;
pub mod furniture;
pub mod greet;
pub mod infomap;
pub mod locomotion;
pub mod navmesh;
pub mod package;
pub mod procedure;
pub mod rng;
pub mod time;

pub use act::{Act, Arm, Casts, Deed, Uses};
pub use actor::{
    ActorMemory, ActorSpec, ActorStats, Ai, AiActor, AiConfig, AiEvent, AiHost, Frame,
    MovementModes, Stance, TickStats,
};
pub use flight::{
    Cue, Flier, FlierState, FlightMemory, FlightSpeeds, GraphPose, Phase, Source, Wish,
};
pub use greet::{Greet, GreetTopic, GreetWay};
pub use locomotion::{ClipBlend, GaitBlend, Mover, Steer};
pub use navmesh::{Edge, NavMeshData, NavTri, NavWorld, Path, PathError, PathLimits, TriRef};
pub use package::{Location, Package, PackageLocation, ProcedureKind, Target, select};
pub use procedure::{ACTIVATE_REACH, Activity, MoveStatus, Order, Procedure};
pub use rng::Rng;
pub use time::{GameTime, SleepHours, schedule_allows};
