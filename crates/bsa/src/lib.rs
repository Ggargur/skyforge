//! Clean-room reader for Bethesda BSA archives, versions 104 (Oblivion /
//! Skyrim LE, zlib) and 105 (Skyrim SE, LZ4 frame).
//!
//! Implemented from public format documentation (UESP "Skyrim Mod:Archive
//! File Format"); no Bethesda code was consulted.

pub mod archive;
mod codec;
mod cursor;
pub mod error;
pub mod hash;
mod path;
#[cfg(any(test, feature = "writer"))]
pub mod writer;

pub use archive::{Archive, ArchiveFlags, FileEntry, FileFlags, Header, Version};
pub use error::{Error, Result};
pub use hash::{hash_file, hash_folder};

#[cfg(any(test, feature = "writer"))]
pub use writer::ArchiveWriter;
