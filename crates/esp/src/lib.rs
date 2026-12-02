//! `sky-esp`: zero-copy parser for TES5 (Skyrim SE) plugin files (ESM/ESP/ESL).

mod bytes;
pub mod error;
pub mod group;
pub mod header;
pub mod plugin;
pub mod record;
pub mod subrecord;
#[cfg(any(test, feature = "testutil"))]
pub mod testutil;

pub use error::{EspError, Result};
pub use group::{Entries, Entry, Group, Records};
pub use header::{GroupHeader, GroupLabel, GroupType, HEADER_SIZE, RecordHeader, Signature};
pub use plugin::{FLAG_LIGHT, FLAG_LOCALIZED, FLAG_MASTER, Plugin, PluginHeader};
pub use record::{FLAG_COMPRESSED, Record};
pub use subrecord::{Subrecord, Subrecords, decode_zstring};
