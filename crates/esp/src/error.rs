//! Error type for the plugin parser.

use thiserror::Error;

/// Errors produced while parsing a plugin file.
#[derive(Debug, Error)]
pub enum EspError {
    /// The input ended before a structure could be read completely.
    #[error(
        "unexpected end of data at offset {offset:#x}: needed {needed} bytes, {available} available"
    )]
    UnexpectedEof {
        offset: usize,
        needed: usize,
        available: usize,
    },
    /// A group's size field is smaller than its header or overruns its parent.
    #[error("invalid group size {size} at offset {offset:#x}")]
    BadGroupSize { offset: usize, size: u32 },
    /// A record's data size overruns its parent.
    #[error("invalid record data size {size} at offset {offset:#x}")]
    BadRecordSize { offset: usize, size: u32 },
    /// A subrecord's size overruns the record data.
    #[error("invalid subrecord size {size} at offset {offset:#x}")]
    BadSubrecordSize { offset: usize, size: u32 },
    /// A group header carries an unknown group type.
    #[error("unknown group type {0}")]
    BadGroupType(i32),
    /// The file does not start with a TES4 record.
    #[error("not a TES4 plugin: first record is {0:?}")]
    NotAPlugin(String),
    /// A required subrecord is absent or malformed.
    #[error("missing or malformed subrecord {0}")]
    BadSubrecord(&'static str),
    /// Subrecords were requested from a compressed record without decompressing it.
    #[error("record is compressed; decompress it first")]
    Compressed,
    /// A compressed record's zlib stream is invalid.
    #[error("zlib decompression failed: {0}")]
    Decompress(#[source] std::io::Error),
    /// A compressed record inflated to a size different from its declared size.
    #[error("decompressed size mismatch: declared {expected}, got {actual}")]
    DecompressedSizeMismatch { expected: usize, actual: usize },
    /// A top-level entry was a record where a group was expected.
    #[error("expected a GRUP at offset {0:#x}")]
    ExpectedGroup(usize),
    /// A GRUP was found where a record was expected.
    #[error("expected a record at offset {0:#x}, found GRUP")]
    ExpectedRecord(usize),
    /// I/O error while opening or mapping a file.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// Convenience alias.
pub type Result<T> = std::result::Result<T, EspError>;
