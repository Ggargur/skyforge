//! Clean-room reader for Skyrim SE HKX packfiles: skeletons and
//! spline-compressed animations.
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
//! Behavior graphs (`hkbBehaviorGraph` and friends), tagfiles, the 32-bit
//! Skyrim LE layout, wavelet / delta compressed animations, float tracks
//! and annotations are not read.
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
//! Implemented from public descriptions only; no Havok SDK or Bethesda
//! code was used or consulted:
//!
//! * the packfile layout (header, section headers, fixup tables, class
//!   name records) as documented by the open-source hkxpack project
//!   (github.com/Dexesttp/hkxpack) and the HKX2 library's description of
//!   the 2010 packfile (github.com/ret2end/HKX2Library);
//! * class member lists of the Havok 2010.2 animation classes from the
//!   class dumps published with those projects (the offsets here are
//!   derived from them and the alignment rules, see [`classes`]);
//! * the spline-compression layout (track masks, B-spline channels,
//!   quantized quaternion formats) from the public reverse-engineering
//!   write-ups of `hkaSplineCompressedAnimation` (the format notes of the
//!   HavokLib / HavokMax projects, github.com/PredatorCZ, and the XeNTaX
//!   forum threads on Havok spline animations).
//!
//! These external notes and projects were read only as descriptions of
//! the file format; no code from them (or from any other source) was
//! copied, translated or linked.
//!
//! Every layout choice was checked on the vanilla files: see
//! `tests/real_data.rs` (parse every `.hkx` of the animation archive,
//! decode the humans' idle against their skeleton).

pub mod animdata;
pub mod behavior;
pub mod classes;
pub mod error;
pub mod graph;
pub mod packfile;
pub mod quant;
pub mod spline;
#[cfg(any(test, feature = "writer"))]
pub mod writer;
#[cfg(any(test, feature = "writer"))]
pub mod writer_behavior;

pub use classes::{Animation, AnimationContainer, AnimationData, Binding, Bone, Skeleton};
pub use error::{HkxError, Result};
pub use packfile::Packfile;
pub use spline::{QsTransform, SplineAnimation};
#[cfg(test)]
mod graph_tests;
#[cfg(test)]
mod tests;
