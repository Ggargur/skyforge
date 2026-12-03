//! Papyrus PEX (compiled script) reader, writer and disassembler for Skyrim
//! (big-endian, game id 1).
//!
//! Clean-room: built from the public UESP page "Skyrim Mod:Compiled Script
//! File Format". Strings stay as indices into the string table; resolve them
//! with [`Pex::string`].

mod disasm;
mod error;
mod model;
pub mod opcode;
mod parse;
mod write;

pub use disasm::disassemble;
pub use error::{ArgError, Error, Result, WriteError};
pub use model::*;
pub use opcode::{ArgKind, Opcode};
