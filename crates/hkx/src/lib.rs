//! Clean-room reader for Skyrim SE HKX packfiles: skeletons,
//! spline-compressed animations and behavior graphs.
//!
//! Skyrim SE stores skeletons (`skeleton.hkx`), animations and behavior
//! graphs as binary Havok packfiles, `hk_2010.2.0-r1`, 64-bit little
//! endian. This crate reads:
//!
//! * the container ([`packfile`]): header, sections, local, global and
//!   virtual fixups;
//! * `hkaAnimationContainer`, `hkaSkeleton`, `hkaAnimationBinding`
//!   ([`classes`]);
//! * `hkaSplineCompressedAnimation` with a full decode of its tracks
//!   ([`spline`], [`quant`]) and `hkaInterleavedUncompressedAnimation`.
//!
//! * behavior projects, characters and graphs (`hkbProjectData`,
//!   `hkbCharacterData`, `hkbBehaviorGraph`: state machines, clip
//!   generators, blenders, selectors, references, the wrappers between
//!   them and the modifiers that write variables) ([`behavior`]), with
//!   the project's animation data
//!   text files ([`animdata`]: clip triggers and root motion), and a
//!   runtime that plays a project's graphs ([`graph`]).
//!
//! Tagfiles, the 32-bit Skyrim LE layout, wavelet / delta compressed
//! animations and float tracks are not read, nor are the settings of the
//! modifiers the runtime does not run ([`graph`] lists them).
//!
//! # Safety on hostile input
//!
//! Every read is bounds-checked; arrays are checked against the data that
//! must hold them before anything is allocated for them; track, bone and
//! degree counts are capped; spline blocks may not overlap, so decoding
//! work stays linear in the file size.
//!
//! # Sources
//!
//! Implemented from published descriptions; no Havok SDK or Bethesda code
//! was used or consulted. The class descriptions have their origin in the
//! game: see the second and third points, and `docs/clean-room.md`
//! ("Published reverse-engineering" and "The animation files") for the
//! conditions.
//!
//! * the packfile layout (header, section headers, fixup tables, class
//!   name records) as documented by the open-source hkxpack project
//!   (github.com/Dexesttp/hkxpack) and the HKX2 library's description of
//!   the 2010 packfile (github.com/ret2end/HKX2Library);
//! * class member lists of the Havok 2010.2 animation classes from
//!   HKX2Library (`HKX2/Autogen` and `HKX2/Manual`), whose README says
//!   they were generated from Skyrim's classes, dumped by an SKSE
//!   plugin; hkxpack ships no class descriptions (the offsets here are
//!   derived from the lists and the alignment rules, see [`classes`]);
//! * the behavior classes' members from HKX2Library too, and the
//!   events, variables and animation data the community's behavior tools
//!   document (hkxcmd, Nemesis and FNIS notes; see [`behavior`] and
//!   [`animdata`]);
//! * the format of the compressed bytes in the `data` array of
//!   `hkaSplineCompressedAnimation` (track masks, B-spline channels,
//!   quantized quaternions), which is no class layout. TODO(unverified):
//!   its source cannot be told. It was credited to the HavokLib / HavokMax
//!   projects and forum threads without a page, and nothing found says how
//!   they learned the format; [`spline`] lists what the game's files
//!   confirm by themselves and what they do not.
//!
//! No code from these projects (or from any other source) was copied,
//! translated or linked.
//!
//! The layouts were checked on the vanilla files. `tests/it/real_data.rs`
//! reads the skeletons and animations of the animation archive and decodes
//! the humans' idle against their skeleton; `tests/it/behavior_real.rs`
//! reads the behavior graphs and plays the human project (standing,
//! walking, turning, sitting). `layout_tests` holds the behavior layouts to
//! the files member by member, and `tests/it/spline_real.rs` the
//! compressed data.

pub mod animdata;
pub mod behavior;
pub mod classes;
pub mod error;
pub mod graph;
pub mod packfile;
pub mod paired;
pub mod quant;
pub mod spline;
#[cfg(any(test, feature = "writer"))]
pub mod writer;
#[cfg(any(test, feature = "writer"))]
pub mod writer_behavior;

pub use classes::{
    Animation, AnimationContainer, AnimationData, AnnotationTrack, Binding, Bone, Skeleton,
};
pub use error::{HkxError, Result};
pub use packfile::Packfile;
pub use spline::{QsTransform, SplineAnimation};
#[cfg(test)]
mod graph_tests;
#[cfg(test)]
mod layout_tests;
#[cfg(test)]
mod tests;
