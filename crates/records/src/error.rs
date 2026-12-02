//! Error types with record/subrecord context.

use std::fmt;

use sky_esp::{EspError, Signature};
use thiserror::Error;

/// What went wrong while decoding a field.
#[derive(Debug, Error)]
pub enum ErrorKind {
    #[error(transparent)]
    Esp(#[from] EspError),
    #[error("truncated field: needed {needed} bytes at offset {offset}, {available} available")]
    Truncated {
        offset: usize,
        needed: usize,
        available: usize,
    },
    #[error("{extra} unexpected trailing bytes")]
    TrailingBytes { extra: usize },
    #[error("unexpected size {actual}, expected one of {allowed:?}")]
    BadSize {
        allowed: &'static [usize],
        actual: usize,
    },
    #[error("size {actual} is not a multiple of {unit}")]
    NotMultiple { unit: usize, actual: usize },
    #[error("expected record {expected}, found {found}")]
    WrongRecord {
        expected: Signature,
        found: Signature,
    },
    #[error("invalid value: {0}")]
    Invalid(&'static str),
}

/// A decoding failure, tagged with the record FormID and subrecord signature.
#[derive(Debug, Error)]
pub struct DecodeError {
    pub record: Signature,
    pub form_id: u32,
    pub subrecord: Option<Signature>,
    #[source]
    pub kind: ErrorKind,
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {:08X}", self.record, self.form_id)?;
        if let Some(s) = self.subrecord {
            write!(f, " subrecord {s}")?;
        }
        write!(f, ": {}", self.kind)
    }
}

pub type Result<T, E = DecodeError> = std::result::Result<T, E>;

/// Errors parsing a localized strings file.
#[derive(Debug, Error)]
pub enum StringsError {
    #[error("strings file too short: {0} bytes")]
    TooShort(usize),
    #[error("directory of {count} entries does not fit in {len} bytes")]
    DirectoryOverrun { count: u32, len: usize },
    #[error("data size {declared} does not match the {actual} bytes present")]
    DataSizeMismatch { declared: u32, actual: usize },
    #[error("string {id:#x} has offset {offset} outside the data block")]
    BadOffset { id: u32, offset: u32 },
    #[error("string {id:#x} has length {len} overrunning the data block")]
    BadLength { id: u32, len: u32 },
    #[error("string {id:#x} is not NUL-terminated")]
    Unterminated { id: u32 },
}
