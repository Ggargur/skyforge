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
//! 2. One line in [`OPTIONAL`], where its tag sorts: its tag, its version
//!    and its file. Reading, writing, the list of tags
//!    ([`crate::OPTIONAL_SECTIONS`]) and the version check all come from
//!    the table. In the file it follows the sections there were before the
//!    table was sorted, by tag.
//! 3. The state itself in `sky-runtime`: a `*Snapshot` type and how it is
//!    taken and restored in the feature's own file, a field on
//!    `RuntimeSnapshot` and one line each in `Runtime::snapshot` and
//!    `Runtime::restore`. The field lists are by name: put each line where
//!    the name sorts, not at the end.
//!
//! `tests/it/sections_table.rs` runs every entry of the table through
//! round-trips, truncation and mutation: add something to the section in
//! its `full_save()` and a line with its bytes to `PINS`.

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::Result;

mod activators;
mod actor_values;
mod ai;
mod alias_gifts;
mod anim_registrations;
mod barter;
mod bodies;
mod body_looks;
mod books;
mod breath;
mod cart_idles;
mod character;
mod common;
mod controls;
mod crafting;
mod crime;
mod deferred_kill;
mod deleting;
mod destruction;
mod dialogue;
mod favorites;
mod flights;
mod followers;
mod harvest;
mod inventories;
mod magic;
mod markers;
mod natives;
mod owners;
mod player_marker;
mod powers;
mod progression;
mod quest_runs;
mod questions;
mod race_switch;
mod ragdolls;
mod resets;
mod rides;
mod runes;
mod runtime;
mod scene_idles;
mod scenes;
mod script_effects;
mod shouts;
mod sight;
mod sounds;
mod speech;
mod stats;
mod story;
mod summons;
mod teammates;
mod tethers;
mod thievery;
mod torch;
mod translations;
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

/// An entry of [`OPTIONAL`], whose file is `$file`.
macro_rules! section {
    ($tag:literal, $version:literal, $file:ident) => {
        SavedSection {
            tag: *$tag,
            version: $version,
            write: $file::write,
            read: $file::read,
        }
    };
}

/// The optional sections, by tag: a new one goes where its tag sorts, so
/// that two branches adding one each do not meet. Older builds skip the
/// ones they do not know. Their order in the file is [`in_file_order`]'s.
pub(crate) const OPTIONAL: &[SavedSection] = &[
    // Delayed activations and what moving objects were left in.
    section!(b"ACTV", 1, activators),
    // Version 2 added the side a marker is entered from, 3 whether a
    // script's move keeps a rider off its horse, 4 whether the package
    // told its end.
    section!(b"AIPR", 6, ai),
    // The aliases whose reference had their items.
    section!(b"ALGV", 1, alias_gifts),
    section!(b"ANRG", 1, anim_registrations),
    section!(b"ASKS", 1, questions),
    // Version 2 added the actors held down and the protected bases.
    section!(b"AVAL", 2, actor_values),
    // What scripts did to actors' bodies: alpha, stage, ash pile.
    section!(b"BODY", 1, body_looks),
    section!(b"BOOK", 1, books),
    // Seconds the player has held its breath.
    section!(b"BRTH", 1, breath),
    section!(b"BRTR", 1, barter),
    section!(b"CART", 1, tethers),
    // Character creation: race, sex and name.
    section!(b"CHAR", 1, character),
    // The cart idle each rider plays.
    section!(b"CIDL", 1, cart_idles),
    section!(b"CRFT", 1, crafting),
    // The days served and the gear of the sentence are appended at the
    // end: a build before them reads what it knew and skips the rest.
    section!(b"CRIM", 1, crime),
    section!(b"CTRL", 1, controls),
    // References `Delete` was called on that something still holds.
    section!(b"DELE", 1, deleting),
    // Actors whose death is held back.
    section!(b"DKIL", 1, deferred_kill),
    section!(b"DLOG", 1, dialogue),
    section!(b"DSTR", 1, destruction),
    section!(b"FAVS", 1, favorites),
    // Ranks scripts set and the actors trades dressed.
    section!(b"FLWR", 1, followers),
    section!(b"FLYR", 1, flights),
    // The plants harvested.
    section!(b"HARV", 1, harvest),
    // Version 2 added the stolen counts and the item state, 3 the hands.
    section!(b"INVT", 3, inventories),
    section!(b"MAGI", 1, magic),
    section!(b"MARK", 1, markers),
    section!(b"NATV", 1, natives),
    section!(b"OWNR", 1, owners),
    section!(b"PHYS", 1, bodies),
    section!(b"PIDL", 1, scene_idles),
    section!(b"PMRK", 1, player_marker),
    section!(b"PROG", 1, progression),
    section!(b"PWRS", 1, powers),
    // The last finished run of each quest reset since.
    section!(b"QRUN", 1, quest_runs),
    // The player's switched race and beast form.
    section!(b"RCSW", 1, race_switch),
    section!(b"RGDL", 1, ragdolls),
    section!(b"RIDE", 1, rides),
    section!(b"RSET", 1, resets),
    // The runes laid and not yet gone off.
    section!(b"RUNE", 1, runes),
    section!(b"SCFX", 1, script_effects),
    section!(b"SCNE", 1, scenes),
    section!(b"SGHT", 1, sight),
    section!(b"SHOU", 1, shouts),
    section!(b"SKY_", 1, weather),
    section!(b"SOND", 1, sounds),
    section!(b"SPCH", 1, speech),
    section!(b"STAT", 1, stats),
    section!(b"STMG", 1, story),
    section!(b"SUMN", 1, summons),
    section!(b"TEAM", 1, teammates),
    section!(b"THIF", 1, thievery),
    // References on their way (`TranslateTo`).
    section!(b"TRAN", 1, translations),
    // Seconds the player's torch has burned.
    section!(b"TRCH", 1, torch),
    section!(b"TRIG", 1, triggers),
];

/// The sections that had their place in the file before the table was kept
/// by tag, in that order. Closed: a section added since is not listed here.
#[rustfmt::skip]
const FIRST: &[&[u8; 4]] = &[
    b"AVAL", b"DLOG", b"SKY_", b"INVT", b"MAGI", b"SHOU", b"CRIM", b"BRTR",
    b"THIF", b"BOOK", b"CRFT", b"SOND", b"AIPR", b"PHYS", b"RGDL", b"STAT",
    b"PROG", b"RSET", b"SPCH", b"SCNE", b"SUMN", b"STMG", b"OWNR", b"FLYR",
    b"FAVS", b"MARK", b"TEAM", b"CTRL", b"CART", b"RIDE", b"CHAR", b"TRIG",
];

/// The sections in the order they are written and read (each after
/// `RUNT`): those of [`FIRST`], then the others by tag.
pub(crate) fn in_file_order() -> impl Iterator<Item = &'static SavedSection> {
    let later = OPTIONAL.iter().filter(|s| !FIRST.contains(&&s.tag));
    FIRST.iter().filter_map(|tag| optional(tag)).chain(later)
}

/// The tags of [`OPTIONAL`], by tag.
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
