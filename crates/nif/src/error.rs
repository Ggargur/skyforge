//! Error type for the NIF parser.

use thiserror::Error;

/// Errors produced while parsing a NIF file.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum NifError {
    /// The input ended before a structure could be read completely.
    #[error("unexpected end of data at offset {offset:#x} while reading {what}")]
    Truncated { what: &'static str, offset: usize },
    /// The header line or a header field is malformed.
    #[error("bad header: {0}")]
    BadHeader(String),
    /// The file is a NIF, but not a version this parser supports.
    #[error("unsupported NIF version {version:#010x} (user version {user_version})")]
    UnsupportedVersion { version: u32, user_version: u32 },
    /// A block's type index points outside the block type table.
    #[error("block {block}: type index {index} out of range")]
    BadTypeIndex { block: usize, index: u16 },
    /// A known block type did not consume exactly its declared size.
    #[error("block {block} ({type_name}): declared {declared} bytes, parsed {parsed}")]
    BlockSizeMismatch {
        block: usize,
        type_name: String,
        declared: usize,
        parsed: usize,
    },
    /// Error inside a block (wraps the inner error with block context).
    #[error("block {block} ({type_name}): {source}")]
    InBlock {
        block: usize,
        type_name: String,
        #[source]
        source: Box<NifError>,
    },
    /// A string index does not point into the header string table.
    #[error("string index {0} out of range")]
    BadStringIndex(u32),
    /// A value is out of its documented range.
    #[error("invalid {what}: {value}")]
    Invalid { what: &'static str, value: u64 },
}

/// Convenience alias.
pub type Result<T> = std::result::Result<T, NifError>;

/// A recoverable problem found while parsing. The affected block was
/// kept as [`crate::Block::Unknown`] so the rest of the file stays usable.
#[derive(Debug, Clone, PartialEq)]
pub struct Warning {
    /// Index of the affected block.
    pub block: u32,
    /// Its type name from the header.
    pub type_name: String,
    /// Why it could not be decoded.
    pub error: NifError,
}
