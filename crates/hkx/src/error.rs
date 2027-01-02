//! Error type for the HKX reader.

use thiserror::Error;

/// Errors produced while reading an HKX file.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum HkxError {
    /// The input ended before a structure could be read completely.
    #[error("unexpected end of data at offset {offset:#x} while reading {what}")]
    Truncated { what: &'static str, offset: usize },
    /// Not a packfile (tagfiles and XML are not supported).
    #[error("not an HKX packfile (magic {0:#010x})")]
    BadMagic(u32),
    /// A packfile, but not the SSE layout this reader supports.
    #[error("unsupported packfile layout: {0}")]
    Unsupported(String),
    /// A header, section or fixup field is inconsistent.
    #[error("malformed packfile: {0}")]
    Malformed(String),
    /// A pointer field that must be set has no fixup.
    #[error("{what}: null or dangling pointer at {offset:#x}")]
    BadPointer { what: &'static str, offset: u32 },
    /// An array is larger than the data that could hold it.
    #[error("{what}: array of {count} elements at {offset:#x} does not fit")]
    BadArray {
        what: &'static str,
        offset: u32,
        count: u32,
    },
    /// A required object is missing from the file.
    #[error("no {0} in the file")]
    Missing(&'static str),
    /// An object of a class this reader does not know (e.g. a wavelet or
    /// delta compressed animation).
    #[error("unknown class {0}")]
    UnknownClass(String),
    /// Animation data that this reader cannot decode.
    #[error("animation: {0}")]
    Animation(String),
}

pub type Result<T> = std::result::Result<T, HkxError>;
