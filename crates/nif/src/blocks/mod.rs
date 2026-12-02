//! Block types and the per-type dispatcher.

use crate::error::Result;

/// One decoded block.
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    /// A type this crate does not decode; skipped using the header block size.
    Unknown { type_name: String, bytes: Vec<u8> },
}

impl Block {
    /// `true` for [`Block::Unknown`].
    pub fn is_unknown(&self) -> bool {
        matches!(self, Block::Unknown { .. })
    }
}

/// Keeps one block's bytes; typed decoding comes in later steps.
pub(crate) fn parse_block(type_name: &str, data: &[u8]) -> Result<Block> {
    Ok(Block::Unknown {
        type_name: type_name.to_owned(),
        bytes: data.to_vec(),
    })
}
