use std::io;

/// Errors produced while reading or writing a BSA archive.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("not a BSA archive (bad magic)")]
    BadMagic,
    #[error("unsupported BSA version {0} (expected 104 or 105)")]
    UnsupportedVersion(u32),
    #[error("archive truncated while reading {0}")]
    Truncated(&'static str),
    #[error("corrupt archive: {0}")]
    Corrupt(String),
    #[error("decompression failed: {0}")]
    Decompress(String),
    #[error("decompressed size mismatch: expected {expected}, got {actual}")]
    SizeMismatch { expected: u64, actual: u64 },
    #[error("invalid name for archive: {0}")]
    InvalidName(String),
}

pub type Result<T> = std::result::Result<T, Error>;
