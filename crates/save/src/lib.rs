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
//!   (the runtime), and the optional ones ([`OPTIONAL_SECTIONS`]), each
//!   of which a save may lack (an older build's) and then loads with that
//!   state empty:
//!   - `AVAL`: actor values and combat targets (without: every actor's
//!     values made from its records);
//!   - `DLOG`: dialogue: responses said, topics added, actors talked with;
//!   - `SKY_`: the current and outgoing weather, the transition and the
//!     override (without: the place picks a weather);
//!   - `INVT`: inventories: the player's items and what it has equipped,
//!     and items the game gave other references;
//!   - `MAGI`: the effects on actors, spells in hands, weapon charges and
//!     poisons;
//!   - `SHOU`: the words of power learned and unlocked, the shouts in
//!     voice slots and the voices recovering;
//!   - `CRIM`: the player's bounty with each faction, the crimes behind
//!     it with their witnesses, whose arrest it resists and whom it
//!     attacked first;
//!   - `BRTR`: when each vendor chest was last filled and the player's
//!     skill experience (without: every restock clock restarts);
//!   - `THIF`: the strain on the lockpick in hand, the locks the player
//!     picked and who caught it pickpocketing;
//!   - `BOOK`: the books the player has read;
//!   - `STAT`: the misc stats (`QueryStat`: the kill counters);
//!   - `CRFT`: the ingredient effects and enchantments the player
//!     learned, the potions, enchantments and items it made, the improved
//!     items and the worn enchantments applied;
//!   - `SOND`: what each sound a `PlayAndWait` waits on plays (without:
//!     each such wait returns at once after the load);
//!   - `AIPR`: what each running actor's AI was doing
//!     ([`sky_ai::ActorMemory`]: package, procedure phase, patrol trail;
//!     without: every actor starts its package afresh);
//!   - `PHYS`: the simulated bodies something moved, with pose, velocity
//!     and sleep (without: moved clutter rests where the runtime has it);
//!   - `RGDL`: the corpses' ragdolls, body by body (without: a corpse
//!     falls again from its rest pose);
//!   - `PROG`: the player's level, its experience towards the next and
//!     its perk points, and the level each encounter zone and leveled
//!     reference keeps (without: level 1, nothing leveled yet).
//!
//!   An actor's perks are part of its entry in `RUNT`, as the changes
//!   against its records' perks: those added, then (appended, so a save
//!   without them lost none) those removed. Any section found twice
//!   makes the file corrupt.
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
mod game;
mod sections;

use sky_loadorder::{GlobalFormId, LoadOrder};
use sky_papyrus::PStr;
use sky_runtime::RuntimeSnapshot;

pub use codec::MAX_DECODED;
use codec::{MAX_STRING, Reader, Slot, Strings, Writer};
pub use error::{Error, Result};
pub use game::MAX_RAGDOLL_BODIES;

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
const AVAL_VERSION: u32 = 2;
const DLOG_VERSION: u32 = 1;
const SKY_VERSION: u32 = 1;
const INVT_VERSION: u32 = 3;
const MAGI_VERSION: u32 = 1;
const SHOU_VERSION: u32 = 1;
const CRIM_VERSION: u32 = 1;
const BRTR_VERSION: u32 = 1;
const THIF_VERSION: u32 = 1;
const CRFT_VERSION: u32 = 1;
const BOOK_VERSION: u32 = 1;
const SOND_VERSION: u32 = 1;
const AIPR_VERSION: u32 = 1;
const PHYS_VERSION: u32 = 1;
const RGDL_VERSION: u32 = 1;
const STAT_VERSION: u32 = 1;
const PROG_VERSION: u32 = 1;

/// The optional body sections, in the order they are written and read
/// (each after `RUNT`), with their versions. Older builds skip the ones
/// they do not know; a save without one loads with that state empty.
pub const OPTIONAL_SECTIONS: [[u8; 4]; 17] = [
    *b"AVAL", *b"DLOG", *b"SKY_", *b"INVT", *b"MAGI", *b"SHOU", *b"CRIM", *b"BRTR", *b"THIF",
    *b"BOOK", *b"CRFT", *b"SOND", *b"AIPR", *b"PHYS", *b"RGDL", *b"STAT", *b"PROG",
];

fn optional_version(tag: &[u8; 4]) -> Option<u32> {
    Some(match tag {
        b"AVAL" => AVAL_VERSION,
        b"DLOG" => DLOG_VERSION,
        b"SKY_" => SKY_VERSION,
        b"INVT" => INVT_VERSION,
        b"MAGI" => MAGI_VERSION,
        b"SHOU" => SHOU_VERSION,
        b"CRIM" => CRIM_VERSION,
        b"BRTR" => BRTR_VERSION,
        b"THIF" => THIF_VERSION,
        b"BOOK" => BOOK_VERSION,
        b"CRFT" => CRFT_VERSION,
        b"SOND" => SOND_VERSION,
        b"AIPR" => AIPR_VERSION,
        b"PHYS" => PHYS_VERSION,
        b"RGDL" => RGDL_VERSION,
        b"STAT" => STAT_VERSION,
        b"PROG" => PROG_VERSION,
        _ => return None,
    })
}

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

/// What the game keeps outside the runtime: the AI and the simulation.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WorldState {
    /// What each running actor's AI was doing, by reference (`AIPR`).
    pub ai: Vec<sky_ai::ActorMemory>,
    /// The simulated bodies something moved, by key and part (`PHYS`).
    pub bodies: Vec<sky_physics::BodyState>,
    /// The corpses' ragdolls, by key (`RGDL`).
    pub ragdolls: Vec<sky_physics::RagdollState>,
}

/// A save game. See the crate docs.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SaveGame {
    pub info: SaveInfo,
    pub player: Option<PlayerState>,
    pub runtime: RuntimeSnapshot,
    pub world: WorldState,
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
/// ([`OPTIONAL_SECTIONS`]): what a build from before they existed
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
/// optional sections named ([`OPTIONAL_SECTIONS`]; one of each
/// otherwise): for tests of older and of malformed saves.
#[doc(hidden)]
pub fn write_with_section_copies(
    save: &SaveGame,
    plugins: &[&str],
    copies: &[([u8; 4], usize)],
) -> Vec<u8> {
    write_inner(save, plugins, copies, None)
}

/// [`write_with_plugins`] with one of the sections every save has one of
/// (`PLYR`, `PVM_`, `RUNT`) written twice: for tests of malformed saves.
#[doc(hidden)]
pub fn write_with_doubled(save: &SaveGame, plugins: &[&str], tag: [u8; 4]) -> Vec<u8> {
    write_inner(save, plugins, &[], Some(tag))
}

fn write_inner(
    save: &SaveGame,
    plugins: &[&str],
    copies: &[([u8; 4], usize)],
    doubled: Option<[u8; 4]>,
) -> Vec<u8> {
    let twice = |tag: &[u8; 4]| if doubled == Some(*tag) { 2 } else { 1 };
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
            for _ in 0..twice(b"PLYR") {
                let mut w = Writer::new(strings);
                player(&mut w, p);
                section(out, b"PLYR", PLYR_VERSION, &w.buf);
            }
        }
        for _ in 0..twice(b"PVM_") {
            let mut w = Writer::new(strings);
            sections::write_vm(&mut w, &save.runtime.vm);
            section(out, b"PVM_", PVM_VERSION, &w.buf);
        }
        for _ in 0..twice(b"RUNT") {
            let mut w = Writer::new(strings);
            sections::write_runtime(&mut w, &save.runtime);
            section(out, b"RUNT", RUNT_VERSION, &w.buf);
        }
        for tag in &OPTIONAL_SECTIONS {
            for _ in 0..count(tag) {
                let mut w = Writer::new(strings);
                write_optional(&mut w, tag, save);
                let version = optional_version(tag).unwrap_or(1);
                section(out, tag, version, &w.buf);
            }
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

/// Writes the optional section `tag` of `save`.
fn write_optional(w: &mut Writer<'_>, tag: &[u8; 4], save: &SaveGame) {
    let rt = &save.runtime;
    match tag {
        b"AVAL" => sections::write_actor_values(w, rt),
        b"DLOG" => sections::write_dialogue(w, rt),
        b"SKY_" => sections::write_weather(w, rt),
        b"INVT" => sections::write_inventories(w, rt),
        b"MAGI" => sections::write_magic(w, rt),
        b"SHOU" => sections::write_shouts(w, rt),
        b"CRIM" => sections::write_crime(w, rt),
        b"BRTR" => sections::write_barter(w, rt),
        b"THIF" => sections::write_thievery(w, rt),
        b"BOOK" => sections::write_books(w, rt),
        b"STAT" => sections::write_stats(w, rt),
        b"CRFT" => sections::write_crafting(w, rt),
        b"SOND" => game::write_sounds(w, rt),
        b"AIPR" => game::write_ai(w, &save.world),
        b"PHYS" => game::write_bodies(w, &save.world),
        b"RGDL" => game::write_ragdolls(w, &save.world),
        b"PROG" => sections::write_progression(w, rt),
        _ => {}
    }
}

/// Reads the optional section `tag` into `save`.
fn read_optional(r: &mut Reader<'_>, tag: &[u8; 4], save: &mut SaveGame) -> Result<()> {
    let rt = &mut save.runtime;
    match tag {
        b"AVAL" => sections::read_actor_values(r, rt),
        b"DLOG" => sections::read_dialogue(r, rt),
        b"SKY_" => sections::read_weather(r, rt),
        b"INVT" => sections::read_inventories(r, rt),
        b"MAGI" => sections::read_magic(r, rt),
        b"SHOU" => sections::read_shouts(r, rt),
        b"CRIM" => sections::read_crime(r, rt),
        b"BRTR" => sections::read_barter(r, rt),
        b"THIF" => sections::read_thievery(r, rt),
        b"BOOK" => sections::read_books(r, rt),
        b"STAT" => sections::read_stats(r, rt),
        b"CRFT" => sections::read_crafting(r, rt),
        b"SOND" => game::read_sounds(r, rt),
        b"AIPR" => game::read_ai(r, &mut save.world),
        b"PHYS" => game::read_bodies(r, &mut save.world),
        b"RGDL" => game::read_ragdolls(r, &mut save.world),
        b"PROG" => sections::read_progression(r, rt),
        _ => Ok(()),
    }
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
    let mut player_bytes = None;
    let mut vm_bytes = None;
    let mut runtime_bytes = None;
    let mut optional: Vec<([u8; 4], &[u8])> = Vec::new();
    for (tag, version, data) in secs {
        let single = match &tag {
            b"PLYR" => Some((PLYR_VERSION, &mut player_bytes)),
            b"PVM_" => Some((PVM_VERSION, &mut vm_bytes)),
            b"RUNT" => Some((RUNT_VERSION, &mut runtime_bytes)),
            _ => None,
        };
        if let Some((supported, slot)) = single {
            check_version(&tag, version, supported)?;
            if slot.replace(data).is_some() {
                return Err(twice(&tag));
            }
            continue;
        }
        let Some(supported) = optional_version(&tag) else {
            report
                .unknown_sections
                .push(String::from_utf8_lossy(&tag).into_owned());
            continue;
        };
        check_version(&tag, version, supported)?;
        if optional.iter().any(|(t, _)| *t == tag) {
            return Err(twice(&tag));
        }
        optional.push((tag, data));
    }
    // One decode budget for the whole body: each section starts from
    // what the one before left.
    let mut budget = codec::MAX_DECODED;
    let mut decode = |data: &[u8],
                      report: &mut ReadReport,
                      f: &mut dyn FnMut(&mut Reader<'_>) -> Result<()>|
     -> Result<()> {
        let mut r = Reader::new(data, &strings, &plugins);
        r.budget = budget;
        f(&mut r)?;
        report.dropped_forms += r.dropped;
        report.out_of_range_forms += r.out_of_range;
        budget = r.budget;
        Ok(())
    };
    let mut player_state = None;
    if let Some(data) = player_bytes {
        decode(data, &mut report, &mut |r| {
            player_state = read_player(r)?;
            Ok(())
        })?;
    }
    let mut vm = None;
    let data = vm_bytes.ok_or(Error::Missing("PVM_"))?;
    decode(data, &mut report, &mut |r| {
        vm = Some(sections::read_vm(r)?);
        Ok(())
    })?;
    let mut runtime = None;
    let data = runtime_bytes.ok_or(Error::Missing("RUNT"))?;
    decode(data, &mut report, &mut |r| {
        let vm = vm.take().ok_or(Error::Missing("PVM_"))?;
        runtime = Some(sections::read_runtime(r, vm)?);
        Ok(())
    })?;
    let mut save = SaveGame {
        info,
        player: player_state,
        runtime: runtime.ok_or(Error::Missing("RUNT"))?,
        world: WorldState::default(),
    };
    for tag in &OPTIONAL_SECTIONS {
        if let Some((_, data)) = optional.iter().find(|(t, _)| t == tag) {
            decode(data, &mut report, &mut |r| read_optional(r, tag, &mut save))?;
        }
    }
    Ok((save, report))
}

fn twice(tag: &[u8; 4]) -> Error {
    Error::Corrupt(format!("two {} sections", String::from_utf8_lossy(tag)))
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
