//! `sky-records`: typed views over plugin records and localized string tables.

pub mod error;
pub mod field;
pub mod strings;

pub use error::{DecodeError, ErrorKind, Result, StringsError};
pub use field::{Bounds, Cursor, Effect, FormRef, Unknown};
pub use strings::{LString, StringTables, StringsFile, StringsKind};
