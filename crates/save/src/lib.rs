//! `sky-save`: Skyforge's own save game format.
//!
//! A save holds a [`SaveGame`]: a short description, the game time, where
//! the player is ([`PlayerState`]) and the runtime's state
//! ([`sky_runtime::RuntimeSnapshot`], the Papyrus VM included). It is not
//! the original's `.ess` format.
//!
//! # Usage
//!
//! [`write()`] encodes a save against the load order it was made with;
//! [`read`] decodes it against the load order of the game loading it.
//! [`read_info`] reads only the header (description, game time, plugins),
//! for a save list.
//!
//! # Layout
//!
//! All integers in the fixed header are little-endian.
//!
//! | Offset | Size | Field |
//! |---|---|---|
//! | 0 | 8 | magic `SKYFSAVE` |
//! | 8 | 4 | format version ([`FORMAT_VERSION`]) |
//! | 12 | 4 | flags: bit 0, the body is LZ4-compressed (block format) |
//! | 16 | 4 | header length `H` |
//! | 20 | 4 | CRC-32 of the header |
//! | 24 | `H` | header blob |
//! | 24+H | 8 | body length, uncompressed |
//! | 32+H | 8 | body length, as stored |
//! | 40+H | 4 | CRC-32 of the stored body |
//! | 44+H | | body |
//!
//! A blob is a string table (count, then each string as length and UTF-8
//! bytes) followed by sections until the end: a four-byte tag, a section
//! version and a length, then the section's bytes. Inside blobs integers
//! are LEB128 (signed ones zig-zag), floats are little-endian IEEE, strings
//! are indices into the blob's table.
//!
//! - Header sections: `INFO` (description, game days passed, save time)
//!   and `PLUG` (plugin names in load order at save time).
//! - Body sections: `PLYR` ([`PlayerState`]), `PVM_` (the VM), `RUNT`
//!   (the runtime), `AVAL` (actor values and combat targets; a save
//!   without it loads with every actor's values made from its records),
//!   `DLOG` (dialogue: responses said, topics added, actors talked
//!   with; a save without it loads with nothing said),
//!   `SKY_` (the current and outgoing weather, the transition and the
//!   override; a save without it lets the place pick a weather)
//!   `INVT` (inventories: the player's items and what it has
//!   equipped, and items the game gave other references; a save without
//!   it loads with them empty), `MAGI` (the effects on actors, spells in
//!   hands, weapon charges and poisons; a save without it has no effects
//!   on anyone), `CRIM` (the player's bounty with each faction, the
//!   crimes behind it with their witnesses, whose arrest it resists and
//!   whom it attacked first; a save without it has no bounty) and `BRTR`
//!   (when each vendor chest was last filled and the player's skill
//!   experience; a save without it keeps what each chest holds, from
//!   `INVT`, but restarts every restock clock, and has no experience), `THIF` (the strain on the lockpick in hand, the
//!   locks the player picked and who caught it pickpocketing; a save
//!   without it has a new pick, no lock picked and no one wary),
//!   `CRFT` (the ingredient effects and enchantments the player learned,
//!   the potions, enchantments and items it made, the improved items
//!   and the worn enchantments applied; a save without it knows and
//!   made nothing) and `BOOK` (the books the player has read; a save
//!   without it has read none). An
//!   actor's perks are part of its entry in `RUNT`, as the changes
//!   against its records' perks: those added, then (appended, so a
//!   save without them lost none) those removed.
//!
//! # FormIDs
//!
//! A form is written as its plugin's position in the save's `PLUG` table
//! (plus 2; 0 is the null form, 1 a reference created at runtime) and its
//! plugin-local id. Reading maps each saved plugin to its position in the
//! current load order by name, so a save survives plugins being reordered,
//! added or removed, with no limit on their number. Whatever belonged to a
//! plugin that is no longer loaded is dropped (the entry holding it, or
//! the value becomes None) and counted in [`ReadReport`].
//!
//! # Versions
//!
//! The format version changes only when old readers cannot read the file
//! at all; [`read`] refuses a newer one. Each section has its own version,
//! bumped when its layout changes incompatibly, and a newer section
//! version is refused; unknown sections are skipped. Sections and each
//! composite entry inside them (an instance, a stack, a frame, a
//! reference, an actor...) are length-prefixed records: a newer build
//! appends fields to a record, an older reader skips them, and a newer
//! reader of an older file sees the record end first and leaves the new
//! fields at their defaults. State of a new kind goes in a new section
//! (as actor values went in `AVAL`), so older builds still load the rest.
//!
//! # Untrusted files
//!
//! Reading never panics and its memory is bounded: the body is capped
//! ([`MAX_BODY`]) and checked against its CRC before it is decompressed
//! into a buffer of the declared size, every count is checked against the
//! bytes left, the memory the decoded elements take is charged to a budget
//! before anything is reserved ([`MAX_DECODED`]: a count of large
//! elements in a small, highly compressible file is refused; so is every
//! string-table entry copied out, so a short list cannot copy a 1 MiB
//! string hundreds of times), every index
//! (strings, plugins, arrays, instances, stacks) is checked, and the VM
//! validates what it restores ([`sky_papyrus::Vm::restore`]). A local id
//! that cannot exist in its plugin (a light plugin's above 0xFFF) is
//! dropped and reported.

mod codec;
mod error;
mod sections;

use sky_loadorder::{GlobalFormId, LoadOrder};
use sky_papyrus::PStr;
use sky_runtime::RuntimeSnapshot;

pub use codec::MAX_DECODED;
use codec::{MAX_STRING, Reader, Slot, Strings, Writer};
pub use error::{Error, Result};

/// Current file format.
pub const FORMAT_VERSION: u32 = 1;
const MAGIC: &[u8; 8] = b"SKYFSAVE";
const FLAG_LZ4: u32 = 1;
/// Largest body this build reads, uncompressed or stored.
pub const MAX_BODY: u64 = 128 << 20;
/// Largest header.
const MAX_HEADER: u32 = 16 << 20;

const INFO_VERSION: u32 = 1;
const PLUG_VERSION: u32 = 1;
const PLYR_VERSION: u32 = 1;
const PVM_VERSION: u32 = 1;
const RUNT_VERSION: u32 = 1;
const AVAL_VERSION: u32 = 1;
const DLOG_VERSION: u32 = 1;
const SKY_VERSION: u32 = 1;
const INVT_VERSION: u32 = 3;
const MAGI_VERSION: u32 = 1;
const CRIM_VERSION: u32 = 1;
const BRTR_VERSION: u32 = 1;
const THIF_VERSION: u32 = 1;
const CRFT_VERSION: u32 = 1;
const BOOK_VERSION: u32 = 1;

/// Which space the player is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Space {
    /// An interior cell.
    Interior(GlobalFormId),
    /// A worldspace.
    Exterior(GlobalFormId),
}

/// Where the player stands and looks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerState {
    pub space: Space,
    /// Feet, game units.
    pub position: [f32; 3],
    /// Radians.
    pub yaw: f32,
    pub pitch: f32,
    /// Flying (the viewer's free camera) rather than walking.
    pub flying: bool,
}

/// What a save list shows.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SaveInfo {
    pub description: String,
    /// `GameDaysPassed`, with the hour as the fraction.
    pub game_days: f64,
    /// Seconds since the Unix epoch when it was saved (0: unknown).
    pub saved_at: u64,
    /// Plugins in load order when it was saved (filled by [`read`]; ignored
    /// by [`write()`], which takes the load order).
    pub plugins: Vec<String>,
}

/// A save game. See the crate docs.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SaveGame {
    pub info: SaveInfo,
    pub player: Option<PlayerState>,
    pub runtime: RuntimeSnapshot,
}

/// What [`read`] had to leave out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReadReport {
    /// Saved plugins that are not in the current load order.
    pub missing_plugins: Vec<String>,
    /// Form references dropped because their plugin is missing.
    pub dropped_forms: usize,
    /// Form references dropped because their local id cannot exist in
    /// their plugin (its light flag changed since the save).
    pub out_of_range_forms: usize,
    /// Sections skipped because this build does not know them.
    pub unknown_sections: Vec<String>,
}

/// Encodes `save`, made under `order`.
pub fn write(save: &SaveGame, order: &LoadOrder) -> Vec<u8> {
    let names: Vec<&str> = order.plugins().iter().map(|p| p.name.as_str()).collect();
    write_with_plugins(save, &names)
}

/// [`write()`] with the load order given as plugin names.
pub fn write_with_plugins(save: &SaveGame, plugins: &[&str]) -> Vec<u8> {
    write_with_section_copies(save, plugins, &[])
}

/// [`write_with_plugins`] leaving out the optional sections in `skip`
/// (`AVAL`, `DLOG`, `SKY_`, `INVT`, `MAGI`, `CRIM`, `BRTR`, `THIF`, `CRFT`, `BOOK`): what a build from before they existed
/// wrote. For tests of reading such saves.
#[doc(hidden)]
pub fn write_without(save: &SaveGame, plugins: &[&str], skip: &[[u8; 4]]) -> Vec<u8> {
    let copies: Vec<([u8; 4], usize)> = skip.iter().map(|t| (*t, 0)).collect();
    write_with_section_copies(save, plugins, &copies)
}

/// [`write_with_plugins`] with `sky` copies of the `SKY_` section: for
/// tests of saves from before the section and of malformed ones.
#[doc(hidden)]
pub fn write_with_sky_sections(save: &SaveGame, plugins: &[&str], sky: usize) -> Vec<u8> {
    write_with_section_copies(save, plugins, &[(*b"SKY_", sky)])
}

/// [`write_with_plugins`] with the given number of copies of the
/// optional sections named (`AVAL`, `DLOG`, `SKY_`, `INVT`, `MAGI`, `CRIM`, `BRTR`, `THIF`, `CRFT`, `BOOK`; one of each
/// otherwise): for tests of older and of malformed saves.
#[doc(hidden)]
pub fn write_with_section_copies(
    save: &SaveGame,
    plugins: &[&str],
    copies: &[([u8; 4], usize)],
) -> Vec<u8> {
    let count = |tag: &[u8; 4]| copies.iter().find(|(t, _)| t == tag).map_or(1, |(_, n)| *n);
    let header = blob(|strings, out| {
        let mut w = Writer::new(strings);
        w.str(&save.info.description);
        w.f64(save.info.game_days);
        w.u64(save.info.saved_at);
        section(out, b"INFO", INFO_VERSION, &w.buf);
        let mut w = Writer::new(strings);
        w.list(plugins, |w, p| w.str(p));
        section(out, b"PLUG", PLUG_VERSION, &w.buf);
    });
    let body = blob(|strings, out| {
        if let Some(p) = &save.player {
            let mut w = Writer::new(strings);
            player(&mut w, p);
            section(out, b"PLYR", PLYR_VERSION, &w.buf);
        }
        let mut w = Writer::new(strings);
        sections::write_vm(&mut w, &save.runtime.vm);
        section(out, b"PVM_", PVM_VERSION, &w.buf);
        let mut w = Writer::new(strings);
        sections::write_runtime(&mut w, &save.runtime);
        section(out, b"RUNT", RUNT_VERSION, &w.buf);
        for _ in 0..count(b"AVAL") {
            let mut w = Writer::new(strings);
            sections::write_actor_values(&mut w, &save.runtime);
            section(out, b"AVAL", AVAL_VERSION, &w.buf);
        }
        for _ in 0..count(b"DLOG") {
            let mut w = Writer::new(strings);
            sections::write_dialogue(&mut w, &save.runtime);
            section(out, b"DLOG", DLOG_VERSION, &w.buf);
        }
        for _ in 0..count(b"SKY_") {
            let mut w = Writer::new(strings);
            sections::write_weather(&mut w, &save.runtime);
            section(out, b"SKY_", SKY_VERSION, &w.buf);
        }
        for _ in 0..count(b"INVT") {
            let mut w = Writer::new(strings);
            sections::write_inventories(&mut w, &save.runtime);
            section(out, b"INVT", INVT_VERSION, &w.buf);
        }
        for _ in 0..count(b"MAGI") {
            let mut w = Writer::new(strings);
            sections::write_magic(&mut w, &save.runtime);
            section(out, b"MAGI", MAGI_VERSION, &w.buf);
        }
        for _ in 0..count(b"CRIM") {
            let mut w = Writer::new(strings);
            sections::write_crime(&mut w, &save.runtime);
            section(out, b"CRIM", CRIM_VERSION, &w.buf);
        }
        for _ in 0..count(b"BRTR") {
            let mut w = Writer::new(strings);
            sections::write_barter(&mut w, &save.runtime);
            section(out, b"BRTR", BRTR_VERSION, &w.buf);
        }
        for _ in 0..count(b"THIF") {
            let mut w = Writer::new(strings);
            sections::write_thievery(&mut w, &save.runtime);
            section(out, b"THIF", THIF_VERSION, &w.buf);
        }
        for _ in 0..count(b"CRFT") {
            let mut w = Writer::new(strings);
            sections::write_crafting(&mut w, &save.runtime);
            section(out, b"CRFT", CRFT_VERSION, &w.buf);
        }
        for _ in 0..count(b"BOOK") {
            let mut w = Writer::new(strings);
            sections::write_books(&mut w, &save.runtime);
            section(out, b"BOOK", BOOK_VERSION, &w.buf);
        }
    });
    let stored = lz4_flex::block::compress(&body);
    let mut out = Vec::with_capacity(64 + header.len() + stored.len());
    out.extend(MAGIC);
    out.extend(FORMAT_VERSION.to_le_bytes());
    out.extend(FLAG_LZ4.to_le_bytes());
    out.extend((header.len() as u32).to_le_bytes());
    out.extend(crc(&header).to_le_bytes());
    out.extend(&header);
    out.extend((body.len() as u64).to_le_bytes());
    out.extend((stored.len() as u64).to_le_bytes());
    out.extend(crc(&stored).to_le_bytes());
    out.extend(&stored);
    out
}

/// Reads only the header: description, game time, plugins.
pub fn read_info(bytes: &[u8]) -> Result<SaveInfo> {
    Ok(split(bytes)?.0)
}

/// Decodes a save for a game running `order`. See the crate docs.
pub fn read(bytes: &[u8], order: &LoadOrder) -> Result<(SaveGame, ReadReport)> {
    let (info, body_at, flags) = split(bytes)?;
    let mut report = ReadReport::default();
    let plugins: Vec<Option<Slot>> = info
        .plugins
        .iter()
        .map(|name| {
            let at = order.index_of(name).and_then(|i| {
                let light = order.get(i)?.is_light;
                Some(Slot {
                    index: u32::try_from(i).ok()?,
                    max_local: if light { 0xFFF } else { 0x00FF_FFFF },
                })
            });
            if at.is_none() {
                report.missing_plugins.push(name.clone());
            }
            at
        })
        .collect();
    let body = body(&bytes[body_at..], flags)?;
    let (strings, secs) = parse_blob(&body)?;
    let mut player_state = None;
    let mut vm = None;
    let mut runtime_bytes = None;
    let mut aval_bytes = None;
    let mut dlog_bytes = None;
    let mut sky_bytes = None;
    let mut invt_bytes = None;
    let mut magi_bytes = None;
    let mut crim_bytes = None;
    let mut brtr_bytes = None;
    let mut thif_bytes = None;
    let mut crft_bytes = None;
    let mut book_bytes = None;
    // One decoding budget for the whole body.
    let mut budget = codec::MAX_DECODED;
    for (tag, version, data) in secs {
        let mut r = Reader::new(data, &strings, &plugins);
        r.budget = budget;
        match &tag {
            b"PLYR" => {
                check_version(&tag, version, PLYR_VERSION)?;
                player_state = read_player(&mut r)?;
            }
            b"PVM_" => {
                check_version(&tag, version, PVM_VERSION)?;
                vm = Some(sections::read_vm(&mut r)?);
            }
            b"RUNT" => {
                check_version(&tag, version, RUNT_VERSION)?;
                runtime_bytes = Some(data);
                continue;
            }
            b"AVAL" => {
                check_version(&tag, version, AVAL_VERSION)?;
                aval_bytes = Some(data);
                continue;
            }
            b"DLOG" => {
                check_version(&tag, version, DLOG_VERSION)?;
                if dlog_bytes.is_some() {
                    return Err(Error::Corrupt("two DLOG sections".into()));
                }
                dlog_bytes = Some(data);
                continue;
            }
            b"SKY_" => {
                check_version(&tag, version, SKY_VERSION)?;
                if sky_bytes.is_some() {
                    return Err(Error::Corrupt("two SKY_ sections".into()));
                }
                sky_bytes = Some(data);
                continue;
            }
            b"INVT" => {
                check_version(&tag, version, INVT_VERSION)?;
                if invt_bytes.is_some() {
                    return Err(Error::Corrupt("two INVT sections".into()));
                }
                invt_bytes = Some(data);
                continue;
            }
            b"MAGI" => {
                check_version(&tag, version, MAGI_VERSION)?;
                if magi_bytes.is_some() {
                    return Err(Error::Corrupt("two MAGI sections".into()));
                }
                magi_bytes = Some(data);
                continue;
            }
            b"CRIM" => {
                check_version(&tag, version, CRIM_VERSION)?;
                if crim_bytes.is_some() {
                    return Err(Error::Corrupt("two CRIM sections".into()));
                }
                crim_bytes = Some(data);
                continue;
            }
            b"BRTR" => {
                check_version(&tag, version, BRTR_VERSION)?;
                if brtr_bytes.is_some() {
                    return Err(Error::Corrupt("two BRTR sections".into()));
                }
                brtr_bytes = Some(data);
                continue;
            }
            b"THIF" => {
                check_version(&tag, version, THIF_VERSION)?;
                if thif_bytes.is_some() {
                    return Err(Error::Corrupt("two THIF sections".into()));
                }
                thif_bytes = Some(data);
                continue;
            }
            b"CRFT" => {
                check_version(&tag, version, CRFT_VERSION)?;
                if crft_bytes.is_some() {
                    return Err(Error::Corrupt("two CRFT sections".into()));
                }
                crft_bytes = Some(data);
                continue;
            }
            b"BOOK" => {
                check_version(&tag, version, BOOK_VERSION)?;
                if book_bytes.is_some() {
                    return Err(Error::Corrupt("two BOOK sections".into()));
                }
                book_bytes = Some(data);
                continue;
            }
            _ => {
                report
                    .unknown_sections
                    .push(String::from_utf8_lossy(&tag).into_owned());
                continue;
            }
        }
        report.dropped_forms += r.dropped;
        report.out_of_range_forms += r.out_of_range;
        budget = r.budget;
    }
    let vm = vm.ok_or(Error::Missing("PVM_"))?;
    let data = runtime_bytes.ok_or(Error::Missing("RUNT"))?;
    let mut r = Reader::new(data, &strings, &plugins);
    r.budget = budget;
    let mut runtime = sections::read_runtime(&mut r, vm)?;
    report.dropped_forms += r.dropped;
    report.out_of_range_forms += r.out_of_range;
    // One decode budget for the whole body: each section starts from
    // what the one before left.
    let mut budget = r.budget;
    if let Some(data) = aval_bytes {
        let mut r = Reader::new(data, &strings, &plugins);
        r.budget = budget;
        sections::read_actor_values(&mut r, &mut runtime)?;
        report.dropped_forms += r.dropped;
        report.out_of_range_forms += r.out_of_range;
        budget = r.budget;
    }
    if let Some(data) = dlog_bytes {
        let mut r = Reader::new(data, &strings, &plugins);
        r.budget = budget;
        sections::read_dialogue(&mut r, &mut runtime)?;
        report.dropped_forms += r.dropped;
        report.out_of_range_forms += r.out_of_range;
        budget = r.budget;
    }
    if let Some(data) = sky_bytes {
        let mut r = Reader::new(data, &strings, &plugins);
        r.budget = budget;
        sections::read_weather(&mut r, &mut runtime)?;
        report.dropped_forms += r.dropped;
        report.out_of_range_forms += r.out_of_range;
        budget = r.budget;
    }
    if let Some(data) = invt_bytes {
        let mut r = Reader::new(data, &strings, &plugins);
        r.budget = budget;
        sections::read_inventories(&mut r, &mut runtime)?;
        report.dropped_forms += r.dropped;
        report.out_of_range_forms += r.out_of_range;
        budget = r.budget;
    }
    if let Some(data) = magi_bytes {
        let mut r = Reader::new(data, &strings, &plugins);
        r.budget = budget;
        sections::read_magic(&mut r, &mut runtime)?;
        report.dropped_forms += r.dropped;
        report.out_of_range_forms += r.out_of_range;
        budget = r.budget;
    }
    if let Some(data) = crim_bytes {
        let mut r = Reader::new(data, &strings, &plugins);
        r.budget = budget;
        sections::read_crime(&mut r, &mut runtime)?;
        report.dropped_forms += r.dropped;
        report.out_of_range_forms += r.out_of_range;
        budget = r.budget;
    }
    if let Some(data) = brtr_bytes {
        let mut r = Reader::new(data, &strings, &plugins);
        r.budget = budget;
        sections::read_barter(&mut r, &mut runtime)?;
        report.dropped_forms += r.dropped;
        report.out_of_range_forms += r.out_of_range;
        budget = r.budget;
    }
    if let Some(data) = thif_bytes {
        let mut r = Reader::new(data, &strings, &plugins);
        r.budget = budget;
        sections::read_thievery(&mut r, &mut runtime)?;
        report.dropped_forms += r.dropped;
        report.out_of_range_forms += r.out_of_range;
        budget = r.budget;
    }
    if let Some(data) = book_bytes {
        let mut r = Reader::new(data, &strings, &plugins);
        r.budget = budget;
        sections::read_books(&mut r, &mut runtime)?;
        report.dropped_forms += r.dropped;
        report.out_of_range_forms += r.out_of_range;
        budget = r.budget;
    }
    if let Some(data) = crft_bytes {
        let mut r = Reader::new(data, &strings, &plugins);
        r.budget = budget;
        sections::read_crafting(&mut r, &mut runtime)?;
        report.dropped_forms += r.dropped;
        report.out_of_range_forms += r.out_of_range;
    }
    Ok((
        SaveGame {
            info,
            player: player_state,
            runtime,
        },
        report,
    ))
}

fn check_version(tag: &[u8; 4], found: u32, supported: u32) -> Result<()> {
    if found > supported {
        return Err(Error::SectionTooNew {
            section: String::from_utf8_lossy(tag).into_owned(),
            found,
            supported,
        });
    }
    Ok(())
}

fn crc(data: &[u8]) -> u32 {
    let mut c = flate2::Crc::new();
    c.update(data);
    c.sum()
}

fn player(w: &mut Writer<'_>, p: &PlayerState) {
    let (kind, space) = match p.space {
        Space::Interior(c) => (0, c),
        Space::Exterior(ws) => (1, ws),
    };
    w.u8(kind);
    w.form(space);
    for x in p.position {
        w.f32(x);
    }
    w.f32(p.yaw);
    w.f32(p.pitch);
    w.bool(p.flying);
}

fn read_player(r: &mut Reader<'_>) -> Result<Option<PlayerState>> {
    let kind = r.u8()?;
    let space = r.form()?;
    let position = [r.f32()?, r.f32()?, r.f32()?];
    let yaw = r.f32()?;
    let pitch = r.f32()?;
    let flying = r.bool()?;
    let Some(space) = space else {
        // The player's space is gone with its plugin.
        return Ok(None);
    };
    let space = match kind {
        0 => Space::Interior(space),
        1 => Space::Exterior(space),
        k => return Err(Error::Corrupt(format!("space kind {k}"))),
    };
    Ok(Some(PlayerState {
        space,
        position,
        yaw,
        pitch,
        flying,
    }))
}

// ---------------------------------------------------------------- blobs

/// Builds a blob: sections are written by `f`, the string table they
/// filled goes first.
fn blob(f: impl FnOnce(&mut Strings, &mut Vec<u8>)) -> Vec<u8> {
    let mut strings = Strings::default();
    let mut secs = Vec::new();
    f(&mut strings, &mut secs);
    let mut out = Vec::with_capacity(secs.len() + strings.list.len() * 16);
    let mut table = Strings::default();
    let mut w = Writer::new(&mut table);
    w.len(strings.list.len());
    for s in &strings.list {
        w.len(s.len());
        w.buf.extend(s.as_bytes());
    }
    out.extend(w.buf);
    out.extend(secs);
    out
}

fn section(out: &mut Vec<u8>, tag: &[u8; 4], version: u32, data: &[u8]) {
    let mut table = Strings::default();
    let mut w = Writer::new(&mut table);
    w.buf.extend(tag);
    w.u32(version);
    w.len(data.len());
    out.extend(w.buf);
    out.extend(data);
}

type Sections<'a> = Vec<([u8; 4], u32, &'a [u8])>;

fn parse_blob(data: &[u8]) -> Result<(Vec<PStr>, Sections<'_>)> {
    let mut r = Reader::new(data, &[], &[]);
    let strings = r.list(|r| {
        let len = r.len()?;
        if len > MAX_STRING {
            return Err(Error::Corrupt(format!("string of {len} bytes")));
        }
        let b = r.bytes(len)?;
        let s = std::str::from_utf8(b).map_err(|_| Error::Corrupt("string not UTF-8".into()))?;
        Ok(PStr::from(s))
    })?;
    let mut secs = Vec::new();
    while !r.at_end() {
        let t = r.bytes(4)?;
        let tag = [t[0], t[1], t[2], t[3]];
        let version = r.u32()?;
        let len = r.len()?;
        secs.push((tag, version, r.bytes(len)?));
    }
    Ok((strings, secs))
}

fn le_u32(b: &[u8], at: usize) -> Result<u32> {
    let s = b.get(at..at + 4).ok_or(Error::Truncated)?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn le_u64(b: &[u8], at: usize) -> Result<u64> {
    let s = b.get(at..at + 8).ok_or(Error::Truncated)?;
    let mut a = [0u8; 8];
    a.copy_from_slice(s);
    Ok(u64::from_le_bytes(a))
}

/// Checks the fixed header and decodes the header blob; returns the info
/// and where the body starts.
fn split(bytes: &[u8]) -> Result<(SaveInfo, usize, u32)> {
    if bytes.len() < 8 || &bytes[..8] != MAGIC {
        return Err(Error::NotASave);
    }
    let version = le_u32(bytes, 8)?;
    if version > FORMAT_VERSION {
        return Err(Error::TooNew {
            found: version,
            supported: FORMAT_VERSION,
        });
    }
    if version == 0 {
        return Err(Error::Corrupt("format version 0".into()));
    }
    let header_len = le_u32(bytes, 16)?;
    if header_len > MAX_HEADER {
        return Err(Error::TooLarge {
            limit: u64::from(MAX_HEADER),
        });
    }
    let header_crc = le_u32(bytes, 20)?;
    let end = 24 + header_len as usize;
    let header = bytes.get(24..end).ok_or(Error::Truncated)?;
    if crc(header) != header_crc {
        return Err(Error::Checksum("header"));
    }
    let (strings, secs) = parse_blob(header)?;
    let mut info = SaveInfo::default();
    let mut have_plugins = false;
    for (tag, v, data) in secs {
        let mut r = Reader::new(data, &strings, &[]);
        match &tag {
            b"INFO" => {
                check_version(&tag, v, INFO_VERSION)?;
                info.description = r.string()?;
                info.game_days = r.f64()?;
                info.saved_at = r.u64()?;
            }
            b"PLUG" => {
                check_version(&tag, v, PLUG_VERSION)?;
                info.plugins = r.list(|r| r.string())?;
                have_plugins = true;
            }
            _ => {}
        }
    }
    if !have_plugins {
        return Err(Error::Missing("PLUG"));
    }
    let flags = le_u32(bytes, 12)?;
    if flags & !FLAG_LZ4 != 0 {
        return Err(Error::Corrupt(format!("unknown flags {flags:#x}")));
    }
    Ok((info, end, flags))
}

/// Checks and decompresses the body (everything after the header blob).
fn body(rest: &[u8], flags: u32) -> Result<Vec<u8>> {
    let raw_len = le_u64(rest, 0)?;
    let stored_len = le_u64(rest, 8)?;
    let body_crc = le_u32(rest, 16)?;
    if raw_len > MAX_BODY || stored_len > MAX_BODY {
        return Err(Error::TooLarge { limit: MAX_BODY });
    }
    let stored = rest
        .get(20..20 + stored_len as usize)
        .ok_or(Error::Truncated)?;
    if crc(stored) != body_crc {
        return Err(Error::Checksum("body"));
    }
    if flags & FLAG_LZ4 == 0 {
        if raw_len != stored_len {
            return Err(Error::Corrupt("body size does not match its data".into()));
        }
        return Ok(stored.to_vec());
    }
    // LZ4 expands at most 255x: a declared size beyond that is a lie.
    if raw_len > stored_len.saturating_mul(255).saturating_add(16) {
        return Err(Error::Corrupt("body size does not match its data".into()));
    }
    let out = lz4_flex::block::decompress(stored, raw_len as usize)
        .map_err(|e| Error::Corrupt(format!("body: {e}")))?;
    if out.len() as u64 != raw_len {
        return Err(Error::Corrupt("body size does not match its data".into()));
    }
    Ok(out)
}
