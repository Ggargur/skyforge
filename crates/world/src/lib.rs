//! `sky-world`: a record index over the whole load order, interior cell
//! assembly and exterior (worldspace grid) cell assembly with landscape.
//!
//! [`World::build`] indexes every record once (in parallel, one task per
//! plugin): FormID to winning record, interior cells by EditorID, and cell to
//! child groups. The worlds opened over the same files share that index
//! while one of them is held; the levels and the asset probe and reader are
//! each world's own. [`World::interior`] then assembles a [`CellScene`]:
//! lighting, placed instances with normalised model paths and transforms,
//! and lights.
//!
//! Exteriors: the index also walks `WRLD` → world children (persistent cell,
//! exterior block/sub-block groups) and maps `(worldspace, XCLC x, y)` to
//! cells. [`World::exterior`] assembles one grid cell: its own references,
//! the worldspace's persistent references whose position falls inside it
//! (4096 units per cell), and its `LAND` resolved through `LTEX` → `TXST`
//! into a [`Landscape`].
//!
//! Doors: [`World::reference_cell`] finds the cell a reference is placed
//! in (the cell whose child group holds its winning record) and
//! [`World::cell_space`] whether that cell is an interior or belongs to a
//! worldspace, which is what a load door's `XTEL` destination needs.
//!
//! Override semantics: the last plugin in load order that defines a FormID
//! wins. The engine, not this crate, decides visibility: initially-disabled
//! references are kept and flagged, deleted references are dropped.
//!
//! # Rotation convention
//!
//! A placed reference stores three Euler angles in radians (`DATA`), in a
//! right-handed, Z-up space. They are clockwise-positive (Z is a compass
//! heading), so a renderer builds `R = Rx(-x) * Ry(-y) * Rz(-z)` with
//! standard counter-clockwise elementary matrices, applied as `R * p`
//! (Z first, then Y, then X, about fixed world axes).
//! [`Transform::rotation_matrix`] / [`rotation_matrix`] do exactly that. The
//! Z sign is checked against vanilla door teleports, the order against
//! ground pieces that sit on the landscape, in the real-data tests.

pub mod actor_stats;
pub mod actors;
pub mod alternate;
#[cfg(any(test, feature = "testutil"))]
pub mod barter_fixture;
pub mod base_facts;
mod cells;
mod door_ways;
pub mod emittance;
mod error;
mod exterior;
pub mod face;
pub mod grass;
pub mod image_space;
mod index;
#[cfg(any(test, feature = "testutil"))]
pub mod item_fixture;
pub mod items;
pub mod leveling;
#[cfg(any(test, feature = "testutil"))]
pub mod leveling_fixture;
#[cfg(any(test, feature = "testutil"))]
pub mod magic_fixture;
#[cfg(any(test, feature = "testutil"))]
pub mod marker_fixture;
mod markers;
mod parents;
#[cfg(any(test, feature = "testutil"))]
pub mod perk_fixture;
mod persistent;
mod placed_lists;
mod scene;
pub mod settings;
mod shared;
pub mod sky;
#[cfg(any(test, feature = "testutil"))]
pub mod testutil;
pub mod tints;
pub mod water;
pub mod weather;
pub mod weather_state;

pub use actors::{
    ActorInstance, Appearance, AppearanceError, AppearanceOptions, AppearancePart, PartKind,
};
pub use alternate::{ShapeTextures, TextureSet};
pub use cells::CellSpace;
pub use door_ways::{
    DOOR_AUTOMATIC, DOOR_HIDDEN, DOOR_MINIMAL_USE, DoorWay, door_flags, door_open_sound,
};
pub use error::{Error, Result};
pub use exterior::{
    CELL_SIZE, DEFAULT_LAND_DIFFUSE, DEFAULT_LAND_NORMAL, ExteriorCell, LandTexture, Landscape,
    PARENT_USE_CLIMATE, PARENT_USE_IMAGE_SPACE, PARENT_USE_LAND, PARENT_USE_LOD, PARENT_USE_MAP,
    PARENT_USE_SKY_CELL, PARENT_USE_WATER, Quadrant, TextureLayer, Worldspace, grid_of,
    normalize_texture_path,
};
pub use image_space::{Grading, ImageSpace};
pub use index::{AssetProbe, AssetReader, ChildKind, RecordInfo, World, WorldStats};
pub use markers::{MAX_MARKERS, MAX_RADIUS, MapMarker, MapMarkers};
pub use persistent::PersistentActor;
pub use scene::{
    CellLighting, CellScene, DoorLink, EnableParent, Instance, LightInstance, PRIMITIVE_PREFIX,
    RECORD_IS_MARKER, RefFlags, SkipReason, Skipped, Transform, is_primitive_model,
    normalize_model_path, rotation_matrix,
};
pub use water::{CellWater, Related, WaterType, water_height};
