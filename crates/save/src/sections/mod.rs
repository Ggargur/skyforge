//! The body sections: `PVM_` (Papyrus VM), `RUNT` (runtime) and the
//! optional ones in [`OPTIONAL`], each in a file of its own.
//!
//! Fields are written in a fixed order. Each composite entry (an
//! instance, a stack, a frame, a reference, an actor...) is a
//! length-prefixed record, and so is each section: a newer build appends
//! fields at the end of a record or section, an older reader skips them.
//! A newer reader reading an older file sees the record end
//! ([`Reader::at_end`]) before the appended fields and leaves them at
//! their defaults. A layout change that cannot be expressed that way bumps
//! the section's version; state of a new kind (actor values, say) goes in
//! a new section, which older builds skip. A form or handle whose plugin is
//! not loaded any more drops the entry holding it, or reads as None where
//! a None is meaningful (an object variable, a crime faction).
//!
//! # Adding a saved section
//!
//! 1. A file here with `pub(super) fn write(&mut Writer, &SaveGame)` and
//!    `pub(super) fn read(&mut Reader, &mut SaveGame) -> Result<()>`.
//!    What a decoder refuses goes through the snapshot's own `check`
//!    in `sky-runtime` (see `ProgressionSnapshot::check`), not rules
//!    written out a second time here.
//! 2. One entry in [`OPTIONAL`]: its tag, its version and the two
//!    functions. The order is the order they are written and read in
//!    (append new ones at the end). Reading, writing, the list of tags
//!    ([`crate::OPTIONAL_SECTIONS`]) and the version check all come from
//!    the table.
//! 3. The state itself in `sky-runtime`: a `*Snapshot` type and how it is
//!    taken and restored in the feature's own file, a field on
//!    `RuntimeSnapshot` and one line each in `Runtime::snapshot` and
//!    `Runtime::restore`.
//!
//! `tests/it/sections_table.rs` runs every entry of the table through
//! round-trips, truncation and mutation: add something to the section in
//! its `full_save()` and its golden bytes.

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::Result;

mod actor_values;
mod ai;
mod barter;
mod bodies;
mod books;
mod character;
mod common;
mod controls;
mod crafting;
mod crime;
mod dialogue;
mod favorites;
mod flights;
mod inventories;
mod magic;
mod markers;
mod owners;
mod progression;
mod ragdolls;
mod resets;
mod rides;
mod runtime;
mod scenes;
mod shouts;
mod sounds;
mod speech;
mod stats;
mod story;
mod summons;
mod teammates;
mod tethers;
mod thievery;
mod triggers;
mod vm;
mod weather;

pub use ragdolls::MAX_RAGDOLL_BODIES;
pub(crate) use runtime::{read_runtime, write_runtime};
pub use summons::MAX_SUMMON_SECONDS;
pub(crate) use vm::{read_vm, write_vm};

/// An optional section of the body: a save may lack it (an older
/// build's), and then loads with that state empty.
pub(crate) struct SavedSection {
    pub tag: [u8; 4],
    /// Bumped when the layout changes incompatibly; a save with a newer
    /// one is refused.
    pub version: u32,
    pub write: fn(&mut Writer<'_>, &SaveGame),
    pub read: fn(&mut Reader<'_>, &mut SaveGame) -> Result<()>,
}

/// The optional sections, in the order they are written and read (each
/// after `RUNT`). Older builds skip the ones they do not know.
pub(crate) const OPTIONAL: [SavedSection; 32] = [
    // Version 2 added the actors held down and the protected bases.
    SavedSection {
        tag: *b"AVAL",
        version: 2,
        write: actor_values::write,
        read: actor_values::read,
    },
    SavedSection {
        tag: *b"DLOG",
        version: 1,
        write: dialogue::write,
        read: dialogue::read,
    },
    SavedSection {
        tag: *b"SKY_",
        version: 1,
        write: weather::write,
        read: weather::read,
    },
    // Version 2 added the stolen counts and the item state, 3 the hands.
    SavedSection {
        tag: *b"INVT",
        version: 3,
        write: inventories::write,
        read: inventories::read,
    },
    SavedSection {
        tag: *b"MAGI",
        version: 1,
        write: magic::write,
        read: magic::read,
    },
    SavedSection {
        tag: *b"SHOU",
        version: 1,
        write: shouts::write,
        read: shouts::read,
    },
    // The days served and the gear of the sentence are appended at the
    // end: a build before them reads what it knew and skips the rest.
    SavedSection {
        tag: *b"CRIM",
        version: 1,
        write: crime::write,
        read: crime::read,
    },
    SavedSection {
        tag: *b"BRTR",
        version: 1,
        write: barter::write,
        read: barter::read,
    },
    SavedSection {
        tag: *b"THIF",
        version: 1,
        write: thievery::write,
        read: thievery::read,
    },
    SavedSection {
        tag: *b"BOOK",
        version: 1,
        write: books::write,
        read: books::read,
    },
    SavedSection {
        tag: *b"CRFT",
        version: 1,
        write: crafting::write,
        read: crafting::read,
    },
    SavedSection {
        tag: *b"SOND",
        version: 1,
        write: sounds::write,
        read: sounds::read,
    },
    // Version 2 added the side a marker is entered from.
    SavedSection {
        tag: *b"AIPR",
        version: 2,
        write: ai::write,
        read: ai::read,
    },
    SavedSection {
        tag: *b"PHYS",
        version: 1,
        write: bodies::write,
        read: bodies::read,
    },
    SavedSection {
        tag: *b"RGDL",
        version: 1,
        write: ragdolls::write,
        read: ragdolls::read,
    },
    SavedSection {
        tag: *b"STAT",
        version: 1,
        write: stats::write,
        read: stats::read,
    },
    SavedSection {
        tag: *b"PROG",
        version: 1,
        write: progression::write,
        read: progression::read,
    },
    SavedSection {
        tag: *b"RSET",
        version: 1,
        write: resets::write,
        read: resets::read,
    },
    SavedSection {
        tag: *b"SPCH",
        version: 1,
        write: speech::write,
        read: speech::read,
    },
    SavedSection {
        tag: *b"SCNE",
        version: 1,
        write: scenes::write,
        read: scenes::read,
    },
    SavedSection {
        tag: *b"SUMN",
        version: 1,
        write: summons::write,
        read: summons::read,
    },
    SavedSection {
        tag: *b"STMG",
        version: 1,
        write: story::write,
        read: story::read,
    },
    SavedSection {
        tag: *b"OWNR",
        version: 1,
        write: owners::write,
        read: owners::read,
    },
    SavedSection {
        tag: *b"FLYR",
        version: 1,
        write: flights::write,
        read: flights::read,
    },
    SavedSection {
        tag: *b"FAVS",
        version: 1,
        write: favorites::write,
        read: favorites::read,
    },
    SavedSection {
        tag: *b"MARK",
        version: 1,
        write: markers::write,
        read: markers::read,
    },
    SavedSection {
        tag: *b"TEAM",
        version: 1,
        write: teammates::write,
        read: teammates::read,
    },
    SavedSection {
        tag: *b"CTRL",
        version: 1,
        write: controls::write,
        read: controls::read,
    },
    SavedSection {
        tag: *b"CART",
        version: 1,
        write: tethers::write,
        read: tethers::read,
    },
    SavedSection {
        tag: *b"RIDE",
        version: 1,
        write: rides::write,
        read: rides::read,
    },
    // Character creation: race, sex and name.
    SavedSection {
        tag: *b"CHAR",
        version: 1,
        write: character::write,
        read: character::read,
    },
    SavedSection {
        tag: *b"TRIG",
        version: 1,
        write: triggers::write,
        read: triggers::read,
    },
];

/// The tags of [`OPTIONAL`], in order.
pub(crate) const fn optional_tags() -> [[u8; 4]; OPTIONAL.len()] {
    let mut tags = [[0; 4]; OPTIONAL.len()];
    let mut i = 0;
    while i < OPTIONAL.len() {
        tags[i] = OPTIONAL[i].tag;
        i += 1;
    }
    tags
}

/// The optional section with `tag`, if this build knows it.
pub(crate) fn optional(tag: &[u8; 4]) -> Option<&'static SavedSection> {
    OPTIONAL.iter().find(|s| s.tag == *tag)
}
