use thiserror::Error;

/// Parse failure. Every variant carries the byte offset where it was detected.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum Error {
    #[error("unexpected end of data at offset {offset} (needed {needed} more bytes)")]
    UnexpectedEof { offset: usize, needed: usize },
    #[error("bad magic {found:#010x} at offset {offset} (expected 0xFA57C0DE)")]
    BadMagic { offset: usize, found: u32 },
    #[error("unsupported PEX version {major}.{minor} / game {game_id} at offset {offset}")]
    UnsupportedVersion {
        offset: usize,
        major: u8,
        minor: u8,
        game_id: u16,
    },
    #[error("invalid VariableData type tag {tag} at offset {offset}")]
    BadValueType { offset: usize, tag: u8 },
    #[error("invalid boolean byte {value} at offset {offset}")]
    BadBool { offset: usize, value: u8 },
    #[error("unknown opcode {opcode} at offset {offset}")]
    BadOpcode { offset: usize, opcode: u8 },
    #[error("variable argument count is not a non-negative integer at offset {offset}")]
    BadVarargCount { offset: usize },
    #[error("object size field {declared} disagrees with parsed size {actual} at offset {offset}")]
    ObjectSizeMismatch {
        offset: usize,
        declared: u32,
        actual: u32,
    },
    #[error("{extra} trailing bytes after the last object at offset {offset}")]
    TrailingData { offset: usize, extra: usize },
}

impl Error {
    /// Byte offset into the input at which the problem was detected.
    pub fn offset(&self) -> usize {
        match self {
            Error::UnexpectedEof { offset, .. }
            | Error::BadMagic { offset, .. }
            | Error::UnsupportedVersion { offset, .. }
            | Error::BadValueType { offset, .. }
            | Error::BadBool { offset, .. }
            | Error::BadOpcode { offset, .. }
            | Error::BadVarargCount { offset }
            | Error::ObjectSizeMismatch { offset, .. }
            | Error::TrailingData { offset, .. } => *offset,
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Failure while serialising: a count or length does not fit the format's
/// `u16` field.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum WriteError {
    #[error("{what} has {len} entries/bytes, more than the format's 65535 limit")]
    TooLarge { what: &'static str, len: usize },
}

/// An instruction whose arguments do not fit its opcode.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ArgError {
    #[error("{op} takes {expected} fixed arguments, found {found}")]
    WrongCount {
        op: &'static str,
        expected: usize,
        found: usize,
    },
    #[error("{op} argument {index} must be {expected:?}")]
    WrongKind {
        op: &'static str,
        index: usize,
        expected: crate::opcode::ArgKind,
    },
    #[error("{op} takes no variable arguments")]
    UnexpectedVarargs { op: &'static str },
}
