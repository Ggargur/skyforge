//! `sky-world`: a record index over the whole load order and interior cell
//! assembly.
//!
//! [`World::build`] indexes every record once (in parallel, one task per
//! plugin): FormID to winning record, interior cells by EditorID, and cell to
//! child groups. [`World::interior`] then assembles a [`CellScene`]: lighting,
//! placed instances with normalised model paths and transforms, and lights.
//!
//! Override semantics: the last plugin in load order that defines a FormID
//! wins. The engine, not this crate, decides visibility: initially-disabled
//! references are kept and flagged, deleted references are dropped.
//!
//! # Rotation convention
//!
//! A placed reference stores three Euler angles in radians (`DATA`), in a
//! right-handed, Z-up space. They are clockwise-positive (Z is a compass
//! heading), so a renderer builds `R = Rz(-z) * Ry(-y) * Rx(-x)` with
//! standard counter-clockwise elementary matrices, applied as `R * p`
//! (X first, then Y, then Z, about fixed world axes).
//! [`Transform::rotation_matrix`] / [`rotation_matrix`] do exactly that. The
//! Z sign is checked against vanilla door teleports in the real-data tests.

mod error;
mod index;
mod scene;

pub use error::{Error, Result};
pub use index::{ChildKind, World, WorldStats};
pub use scene::{
    CellLighting, CellScene, EnableParent, Instance, LightInstance, RECORD_IS_MARKER, RefFlags,
    SkipReason, Skipped, Transform, normalize_model_path, rotation_matrix,
};
