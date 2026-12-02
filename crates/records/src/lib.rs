//! `sky-records`: typed views over plugin records and localized string tables.
//!
//! Each view implements [`RecordView`]; subrecords the view does not
//! interpret are kept verbatim in its `unknown` list. FormIDs are exposed raw
//! as [`FormRef`] with a helper to resolve them through a `LoadOrder`.

pub mod actors;
pub mod error;
pub mod field;
pub mod items;
pub mod strings;
pub mod world;

#[cfg(test)]
mod tests;

use sky_esp::Record;

pub use actors::{Npc, Race};
pub use error::{DecodeError, ErrorKind, Result, StringsError};
pub use field::{Bounds, Cursor, Effect, FormRef, Unknown};
pub use items::{
    Alch, Armo, Book, Glob, Gmst, Ingr, Kywd, Ligh, Misc, RecordView, Stat, Txst, Weap,
};
pub use strings::{LString, StringTables, StringsFile, StringsKind};
pub use world::{Achr, Cell, Refr};

/// Any supported record, decoded.
#[derive(Debug, Clone, PartialEq)]
pub enum Typed {
    Gmst(Gmst),
    Glob(Glob),
    Kywd(Kywd),
    Txst(Txst),
    Weap(Weap),
    Armo(Armo),
    Alch(Alch),
    Book(Book),
    Misc(Misc),
    Ingr(Ingr),
    Npc(Npc),
    Race(Race),
    Cell(Cell),
    Refr(Refr),
    Achr(Achr),
    Stat(Stat),
    Ligh(Ligh),
}

/// Decodes `rec` by its signature; `Ok(None)` for unsupported record types.
pub fn decode(rec: &Record<'_>, localized: bool) -> Result<Option<Typed>> {
    Ok(Some(match &rec.signature().0 {
        b"GMST" => Typed::Gmst(Gmst::decode(rec, localized)?),
        b"GLOB" => Typed::Glob(Glob::decode(rec, localized)?),
        b"KYWD" => Typed::Kywd(Kywd::decode(rec, localized)?),
        b"TXST" => Typed::Txst(Txst::decode(rec, localized)?),
        b"WEAP" => Typed::Weap(Weap::decode(rec, localized)?),
        b"ARMO" => Typed::Armo(Armo::decode(rec, localized)?),
        b"ALCH" => Typed::Alch(Alch::decode(rec, localized)?),
        b"BOOK" => Typed::Book(Book::decode(rec, localized)?),
        b"MISC" => Typed::Misc(Misc::decode(rec, localized)?),
        b"INGR" => Typed::Ingr(Ingr::decode(rec, localized)?),
        b"NPC_" => Typed::Npc(Npc::decode(rec, localized)?),
        b"RACE" => Typed::Race(Race::decode(rec, localized)?),
        b"CELL" => Typed::Cell(Cell::decode(rec, localized)?),
        b"REFR" => Typed::Refr(Refr::decode(rec, localized)?),
        b"ACHR" => Typed::Achr(Achr::decode(rec, localized)?),
        b"STAT" => Typed::Stat(Stat::decode(rec, localized)?),
        b"LIGH" => Typed::Ligh(Ligh::decode(rec, localized)?),
        _ => return Ok(None),
    }))
}
