//! The level leveled things are made at: the player's level, or the
//! level of the encounter zone they are in, kept once used.
//!
//! Sources: the Creation Kit wiki ("Encounter Zone", "Leveled Actor",
//! "Leveled Item"), UESP "Skyrim:Leveling" and "Skyrim Mod:Mod File
//! Format/ECZN".
//!
//! # Encounter zones
//!
//! An `ECZN` has a minimum and a maximum level (0: none) and flags
//! (`DATA`: owner, location, rank, minimum, flags, maximum). Its level is
//! set when the player enters it (a cell in it is shown,
//! [`World::cell_shown`], or a reference in it is loaded,
//! [`World::reference_level`]): the player's level, at least the minimum
//! (unless "Match PC below minimum level" is set and the player is below
//! it) and at most the maximum. Then it stays. The Creation Kit wiki
//! "Encounter Zone": the zone's level is locked at the first visit (read
//! as a web search's summary only; the wiki and UESP "Skyrim:Leveled
//! Lists" refused a direct read). TODO(unverified): the exterior cells
//! around the player count as entered, as they are loaded.
//!
//! A reference is in the zone its `XEZN` names, else its cell's `XEZN`,
//! else the zone of its cell's location (`XLCN`) or of the nearest
//! parent location (`LCTN` `PNAM`) that has one. TODO(unverified): the
//! location fallback and its order.
//!
//! # References
//!
//! A leveled reference (a leveled actor, an NPC that scales with the
//! player, its leveled outfit and inventory) is made at the level of
//! its zone, or the player's level outside any. Two things ask:
//!
//! * A **look** ([`World::look_level`]: a condition, an alias search, a
//!   name, the appearance of a cell being assembled) keeps nothing and
//!   fixes no zone. It is a function of the kept levels and the player's
//!   level, so it is the same all session while they are, and agrees with
//!   what is decided later at the same levels. When the player has
//!   levelled up in between, the decision may pick another entry of a
//!   leveled list: an actor an alias chose by its race may then be of
//!   another. TODO(unverified): whether the original keeps a pick from
//!   an alias search.
//! * A **decision** keeps the level for the reference, so it looks and
//!   fights the same after the player levels up, as the game keeps a
//!   leveled actor until its cell resets. A reference loaded near the
//!   player ([`World::reference_level`]) fixes its zone as well; one a
//!   script gives items or values while it is far
//!   ([`World::keep_level`]) does not.
//!   TODO(unverified): the original's moment for an actor a script
//!   changes while it is not loaded.
//!
//! A cell may be assembled before the player enters it (a load door's
//! destination is prefetched), and the player may level up in between.
//! The actor shown is the one drawn: it keeps the level its body was
//! picked at ([`World::keep_level_at`]), while its zone, not entered
//! until then, is fixed at the level of the entry.
//!
//! A reference with a level modifier (`XLCM`: Easy, Medium, Hard, Very
//! Hard or None; UESP "Mod File Format/REFR") is made at that level times
//! the matching setting (`fLeveledActorMultEasy` 0.33, `...Medium` 0.67,
//! `...Hard` 1.0, `...VeryHard` 1.25 in `Skyrim.esm`), at least 1; one
//! without it, or with None, at the level itself. TODO(unverified): the
//! modifier is applied to the zone's locked level, not before the zone's
//! bounds.
//!
//! # Resets
//!
//! A cell resets when the player has been away from it for
//! `iHoursToRespawnCell` game hours (240), or `iHoursToRespawnCellCleared`
//! (720) when every hostile actor in it was dead as it was left (UESP
//! "Skyrim:Leveling", "Cell Respawn"; the Creation Kit wiki "Encounter
//! Zone"; both values are `Skyrim.esm`'s). The game tells the world
//! when a cell is assembled ([`World::cell_assembled`]), shown
//! ([`World::cell_shown`]) and hidden ([`World::cell_hidden`]). A cell
//! that is assembled when it is due resets then, before the actors in it
//! are made: the levels kept for its references are dropped (they level
//! anew), except those whose encounter zone has "never resets"; a cell
//! whose zone never resets does not reset on its own (one `Cell.Reset`
//! flagged does). The zone's own locked
//! level is dropped too, unless another shown cell is in the zone, so
//! the zone locks again at the player's level then. The references
//! levelled anew are listed for the runtime ([`Leveling::take_resets`]),
//! which drops what it derived from the old level, with every reference
//! of the cell: the runtime brings back the dead actors that respawn and
//! refills the containers that do (`sky_runtime::cell_resets`; a
//! reference whose own zone never resets, [`World::reference_resets`],
//! stays as it is).
//! TODO(unverified): the original resets a zone when all of its cells
//! have reset; here, when a cell of it resets and no other shown cell
//! uses it. "Cleared" is every placed actor that is an enemy of the
//! player being dead (the runtime decides), not the location's flag.
//!
//! A persistent reference resets with the cell it stands in
//! ([`World::reference_home_cell`]): an interior's persistent group is
//! part of its cell, and a reference of a worldspace's persistent cell
//! (which is never assembled) stands in the grid cell its record's
//! position falls in, which lists it ([`World::cell_residents`]) and
//! whose zone it is in. One standing where no cell is defined has no cell
//! to reset it. TODO(unverified): the original's rule for where a
//! persistent reference belongs for resets and zones.
//!
//! `Cell.Reset` flags a cell ([`World::flag_cell_reset`]).
//!
//! The kept levels, the cell timers and the flags are saved by the runtime
//! ([`Leveling::locks`], [`Leveling::restore`], [`Leveling::cells`],
//! [`Leveling::restore_cells`], [`Leveling::flagged_cells`]).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU16, AtomicU64, Ordering};

use sky_esp::Subrecords;
use sky_loadorder::GlobalFormId;
use sky_records::FormRef;

use crate::placed_rolls::PlacedRoll;
use crate::{CellSpace, World};

/// `ECZN` flag: the zone matches a player below its minimum level.
pub const ECZN_MATCH_PC_BELOW_MIN: u8 = 0x02;
/// `ECZN` flag: the zone never resets.
pub const ECZN_NEVER_RESETS: u8 = 0x01;
/// Kept levels at most (zones and references each).
pub const MAX_LOCKS: usize = 1 << 20;
/// Parent locations followed at most.
const MAX_PARENTS: usize = 16;
/// Record flags of a placed reference.
const PERSISTENT: u32 = 0x400;
const NO_RESPAWN: u32 = 0x4000_0000;

/// A reference's level modifier (`XLCM`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LevelMod {
    Easy,
    Medium,
    Hard,
    VeryHard,
    /// The level as it is.
    None,
}

impl LevelMod {
    /// The modifier of an `XLCM` value (0 to 4); None for any other.
    pub fn from_raw(raw: u32) -> Option<LevelMod> {
        Some(match raw {
            0 => LevelMod::Easy,
            1 => LevelMod::Medium,
            2 => LevelMod::Hard,
            3 => LevelMod::VeryHard,
            4 => LevelMod::None,
            _ => return Option::None,
        })
    }
}

/// The game settings leveling follows, with `Skyrim.esm`'s values.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LevelSettings {
    /// `fLeveledActorMultEasy`.
    pub easy: f32,
    /// `fLeveledActorMultMedium`.
    pub medium: f32,
    /// `fLeveledActorMultHard`.
    pub hard: f32,
    /// `fLeveledActorMultVeryHard`.
    pub very_hard: f32,
    /// `iHoursToRespawnCell`: game hours before a cell resets.
    pub respawn_hours: f32,
    /// `iHoursToRespawnCellCleared`: the same for a cleared cell.
    pub respawn_cleared_hours: f32,
}

impl Default for LevelSettings {
    fn default() -> Self {
        LevelSettings {
            easy: 0.33,
            medium: 0.67,
            hard: 1.0,
            very_hard: 1.25,
            respawn_hours: 240.0,
            respawn_cleared_hours: 720.0,
        }
    }
}

impl LevelSettings {
    /// The load order's values; `Skyrim.esm`'s for what it does not set.
    /// Walks every plugin's settings: read at start, never in a frame.
    pub fn from_world(world: &World<'_>) -> LevelSettings {
        let d = LevelSettings::default();
        let raw = crate::settings::raw_settings(
            world,
            &[
                "fLeveledActorMultEasy",
                "fLeveledActorMultMedium",
                "fLeveledActorMultHard",
                "fLeveledActorMultVeryHard",
                "iHoursToRespawnCell",
                "iHoursToRespawnCellCleared",
            ],
        );
        let float = |i: usize, d: f32| {
            raw[i]
                .map(f32::from_le_bytes)
                .filter(|v| v.is_finite() && *v >= 0.0)
                .unwrap_or(d)
        };
        let hours = |i: usize, d: f32| {
            raw[i]
                .map(|b| i32::from_le_bytes(b) as f32)
                .filter(|v| *v >= 0.0)
                .unwrap_or(d)
        };
        LevelSettings {
            easy: float(0, d.easy),
            medium: float(1, d.medium),
            hard: float(2, d.hard),
            very_hard: float(3, d.very_hard),
            respawn_hours: hours(4, d.respawn_hours),
            respawn_cleared_hours: hours(5, d.respawn_cleared_hours),
        }
    }

    /// `level` after modifier `m`: times the setting, at least 1.
    pub fn modified(&self, level: u16, m: LevelMod) -> u16 {
        let mult = match m {
            LevelMod::Easy => self.easy,
            LevelMod::Medium => self.medium,
            LevelMod::Hard => self.hard,
            LevelMod::VeryHard => self.very_hard,
            LevelMod::None => return level.max(1),
        };
        // `as` saturates: a huge setting cannot overflow.
        ((f32::from(level) * mult) as u16).max(1)
    }

    /// Game hours a cell stays away before it resets.
    pub fn respawn_after(&self, cleared: bool) -> f64 {
        f64::from(if cleared {
            self.respawn_cleared_hours
        } else {
            self.respawn_hours
        })
    }
}

/// When the player left a cell, and whether it was cleared.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CellLeft {
    /// Game hours (`GameDaysPassed` times 24) at which it was left.
    pub hours: f64,
    pub cleared: bool,
}

/// What a cell reset did, for the runtime to follow.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Resets {
    /// The cells that reset.
    pub cells: Vec<GlobalFormId>,
    /// The references whose level was dropped (they level anew).
    pub references: Vec<GlobalFormId>,
    /// Every reference of the cells that reset, for the runtime to bring
    /// back what respawns (see the module docs); at most [`MAX_LOCKS`].
    pub contents: Vec<GlobalFormId>,
}

/// The cell timers: shown cells (this session) and those left.
#[derive(Debug, Default)]
struct Cells {
    shown: BTreeSet<GlobalFormId>,
    left: BTreeMap<GlobalFormId, CellLeft>,
    /// Cells flagged by [`World::flag_cell_reset`], and whether the player
    /// is in each (it waits until he has left).
    flagged: BTreeMap<GlobalFormId, bool>,
    resets: Resets,
}

/// An encounter zone (`ECZN` `DATA`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Zone {
    pub location: Option<GlobalFormId>,
    pub min_level: u8,
    pub max_level: u8,
    pub flags: u8,
}

impl Zone {
    /// The zone's level for a player of `player` (see the module docs).
    pub fn level_for(&self, player: u16) -> u16 {
        let min = u16::from(self.min_level);
        let mut level = if player < min && self.flags & ECZN_MATCH_PC_BELOW_MIN == 0 {
            min
        } else {
            player
        };
        if self.max_level > 0 {
            level = level.min(u16::from(self.max_level));
        }
        level.max(1)
    }
}

/// The levels kept: of each encounter zone and each leveled reference.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LevelLocks {
    pub zones: BTreeMap<GlobalFormId, u16>,
    pub references: BTreeMap<GlobalFormId, u16>,
    /// What placed leveled item references rolled ([`crate::placed_rolls`]).
    pub rolls: BTreeMap<GlobalFormId, PlacedRoll>,
}

/// Where a reference stands, as far as its level goes: what its record
/// and cell say, the same for the whole load order.
#[derive(Debug, Clone, Copy)]
struct LevelPlace {
    /// The zone and its `ECZN` (None: it names no zone record).
    zone: Option<(GlobalFormId, Option<Zone>)>,
    level_mod: Option<LevelMod>,
}

/// The player's level and the kept levels, shared by everything that
/// levels (see the module docs).
#[derive(Debug)]
pub struct Leveling {
    player: AtomicU16,
    locks: Mutex<LevelLocks>,
    cells: Mutex<Cells>,
    settings: Mutex<LevelSettings>,
    /// The game clock in hours (an `f64`'s bits).
    clock: AtomicU64,
    /// Location to its zone, built on first use.
    by_location: std::sync::OnceLock<HashMap<GlobalFormId, GlobalFormId>>,
    /// Each reference's place, read on first use (record data, so a load
    /// or a new game leaves it right).
    places: Mutex<HashMap<GlobalFormId, LevelPlace>>,
    /// What placed leveled items are rolled with: of this run of the
    /// program, as a roll once made is kept.
    seed: u64,
}

impl Default for Leveling {
    fn default() -> Self {
        Leveling {
            player: AtomicU16::new(1),
            locks: Mutex::new(LevelLocks::default()),
            cells: Mutex::new(Cells::default()),
            settings: Mutex::new(LevelSettings::default()),
            clock: AtomicU64::new(0),
            by_location: std::sync::OnceLock::new(),
            places: Mutex::default(),
            seed: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos() as u64),
        }
    }
}

impl Leveling {
    /// The player's level (1 at the start).
    pub fn player_level(&self) -> u16 {
        self.player.load(Ordering::Relaxed)
    }

    pub fn set_player_level(&self, level: u16) {
        self.player.store(level.max(1), Ordering::Relaxed);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, LevelLocks> {
        self.locks.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The levels kept so far, for a save.
    pub fn locks(&self) -> LevelLocks {
        self.lock().clone()
    }

    /// Replaces the kept levels (a load or a new game).
    pub fn restore(&self, locks: LevelLocks) {
        *self.lock() = locks;
    }

    pub(crate) fn roll_seed(&self) -> u64 {
        self.seed
    }

    /// What `reference` rolled, if it was asked.
    pub fn roll(&self, reference: GlobalFormId) -> Option<PlacedRoll> {
        self.lock().rolls.get(&reference).copied()
    }

    /// Keeps `roll` for `reference`, while there is room for `most`.
    pub(crate) fn keep_roll(&self, reference: GlobalFormId, roll: PlacedRoll, most: usize) {
        let mut locks = self.lock();
        if locks.rolls.len() < most || locks.rolls.contains_key(&reference) {
            locks.rolls.insert(reference, roll);
        }
    }

    /// `reference` stays the player's (or is let go again): no reset rolls
    /// it anew while pinned.
    pub fn pin_roll(&self, reference: GlobalFormId, pinned: bool) {
        if let Some(r) = self.lock().rolls.get_mut(&reference) {
            r.pinned = pinned;
        }
    }

    /// The level kept for `reference`, if it was leveled already.
    pub fn kept(&self, reference: GlobalFormId) -> Option<u16> {
        self.lock().references.get(&reference).copied()
    }

    fn cell_lock(&self) -> std::sync::MutexGuard<'_, Cells> {
        self.cells.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The settings leveling follows.
    pub fn settings(&self) -> LevelSettings {
        *self.settings.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_settings(&self, settings: LevelSettings) {
        *self.settings.lock().unwrap_or_else(|e| e.into_inner()) = settings;
    }

    /// The game clock in hours, as the runtime last set it.
    pub fn clock(&self) -> f64 {
        f64::from_bits(self.clock.load(Ordering::Relaxed))
    }

    pub fn set_clock(&self, hours: f64) {
        let hours = if hours.is_finite() { hours } else { 0.0 };
        self.clock.store(hours.to_bits(), Ordering::Relaxed);
    }

    /// The cells the player left, for a save.
    pub fn cells(&self) -> BTreeMap<GlobalFormId, CellLeft> {
        self.cell_lock().left.clone()
    }

    /// The cells flagged for a reset and whether the player is in each,
    /// for a save.
    pub fn flagged_cells(&self) -> BTreeMap<GlobalFormId, bool> {
        self.cell_lock().flagged.clone()
    }

    /// The cells shown now (a save counts them as left at the save).
    pub fn shown_cells(&self) -> Vec<GlobalFormId> {
        self.cell_lock().shown.iter().copied().collect()
    }

    /// Replaces the cell timers (a load or a new game); nothing is shown
    /// until the game shows its cells again, and no reset waits.
    pub fn restore_cells(
        &self,
        left: BTreeMap<GlobalFormId, CellLeft>,
        flagged: BTreeMap<GlobalFormId, bool>,
    ) {
        *self.cell_lock() = Cells {
            shown: BTreeSet::new(),
            left,
            flagged,
            resets: Resets::default(),
        };
    }

    /// The resets since the last call.
    pub fn take_resets(&self) -> Resets {
        std::mem::take(&mut self.cell_lock().resets)
    }

    /// Drops the level kept for `reference` (a created reference that
    /// is gone, so its id never inherits it).
    pub fn forget(&self, reference: GlobalFormId) {
        self.lock().references.remove(&reference);
    }
}

impl World<'_> {
    /// The player's level and the kept levels.
    pub fn leveling(&self) -> &Leveling {
        &self.leveling
    }

    /// The encounter zone `id`; None for anything else.
    pub fn zone(&self, id: GlobalFormId) -> Option<Zone> {
        let order = self.load_order();
        self.with_record(id, |info, body| {
            if info.signature.0 != *b"ECZN" {
                return None;
            }
            let d = Subrecords::new(body.data())
                .flatten()
                .find(|s| s.signature.0 == *b"DATA")?
                .data;
            if d.len() < 12 {
                return None;
            }
            let location = FormRef(u32::from_le_bytes(d[4..8].try_into().ok()?))
                .resolve(order, info.plugin)
                .ok()
                .filter(|g| *g != GlobalFormId::NULL);
            Some(Zone {
                location,
                min_level: d[9],
                flags: d[10],
                max_level: d[11],
            })
        })?
        .ok()
        .flatten()
    }

    /// A form field (`sig`) of record `id`, resolved.
    fn form_field(&self, id: GlobalFormId, sig: &[u8; 4]) -> Option<GlobalFormId> {
        let order = self.load_order();
        self.with_record(id, |info, body| {
            let s = Subrecords::new(body.data())
                .flatten()
                .find(|s| &s.signature.0 == sig)?;
            let raw = u32::from_le_bytes(s.data.get(..4)?.try_into().ok()?);
            FormRef(raw)
                .resolve(order, info.plugin)
                .ok()
                .filter(|g| *g != GlobalFormId::NULL)
        })?
        .ok()
        .flatten()
    }

    /// The zone naming each location, built once.
    fn zones_by_location(&self) -> &HashMap<GlobalFormId, GlobalFormId> {
        self.leveling.by_location.get_or_init(|| {
            let mut out = HashMap::new();
            for id in self.ids_with_signature(*b"ECZN") {
                if let Some(loc) = self.zone(id).and_then(|z| z.location) {
                    out.entry(loc).or_insert(id);
                }
            }
            out
        })
    }

    /// The location (`XLCN`) of `cell`.
    pub fn cell_location(&self, cell: GlobalFormId) -> Option<GlobalFormId> {
        self.form_field(cell, b"XLCN")
    }

    /// The location someone in `cell` is in: the cell's, else, outdoors,
    /// its worldspace's `XLCN`, which stands for all of it (CK wiki "World
    /// Spaces", <https://ck.uesp.net/wiki/World_Spaces>).
    pub fn home_location(&self, cell: GlobalFormId) -> Option<GlobalFormId> {
        self.cell_location(cell)
            .or_else(|| match self.cell_space(cell)? {
                CellSpace::Exterior { world, .. } => self.form_field(world, b"XLCN"),
                CellSpace::Interior => None,
            })
    }

    /// [`World::home_location`] of `cell` and the locations that one is in
    /// (`LCTN` `PNAM`), nearest first.
    pub fn location_chain(&self, cell: GlobalFormId) -> Vec<GlobalFormId> {
        std::iter::successors(self.home_location(cell), |&l| self.form_field(l, b"PNAM"))
            .take(MAX_PARENTS)
            .collect()
    }

    /// The encounter zone of `cell`: its own `XEZN`, else its location's
    /// or the nearest parent location's (see the module docs).
    pub fn cell_zone(&self, cell: GlobalFormId) -> Option<GlobalFormId> {
        if let Some(z) = self.form_field(cell, b"XEZN") {
            return Some(z);
        }
        let mut location = self.form_field(cell, b"XLCN");
        let by_location = self.zones_by_location();
        for _ in 0..MAX_PARENTS {
            let loc = location?;
            if let Some(&z) = by_location.get(&loc) {
                return Some(z);
            }
            location = self.form_field(loc, b"PNAM");
        }
        None
    }

    /// The encounter zone `reference` is in: its own `XEZN`, else its
    /// cell's.
    pub fn reference_zone(&self, reference: GlobalFormId) -> Option<GlobalFormId> {
        if let Some(z) = self.form_field(reference, b"XEZN") {
            return Some(z);
        }
        self.cell_zone(self.reference_home_cell(reference)?)
    }

    /// The level modifier `reference` carries (`XLCM`); None without one.
    pub fn level_mod(&self, reference: GlobalFormId) -> Option<LevelMod> {
        self.with_record(reference, |_, body| {
            let s = Subrecords::new(body.data())
                .flatten()
                .find(|s| s.signature.0 == *b"XLCM")?;
            LevelMod::from_raw(u32::from_le_bytes(s.data.get(..4)?.try_into().ok()?))
        })?
        .ok()
        .flatten()
    }

    /// The level of encounter zone `zone`: kept, or what it would be set
    /// to now. Keeps nothing.
    pub fn zone_look(&self, zone: GlobalFormId) -> u16 {
        self.zone_look_of(zone, || self.zone(zone))
    }

    /// [`World::zone_look`] with the zone's record from `record`, asked
    /// for only when no level is kept.
    fn zone_look_of(&self, zone: GlobalFormId, record: impl FnOnce() -> Option<Zone>) -> u16 {
        if let Some(&l) = self.leveling.lock().zones.get(&zone) {
            return l;
        }
        let player = self.leveling.player_level();
        record().map_or(player, |z| z.level_for(player))
    }

    /// The level of encounter zone `zone`, fixed now if it was not: the
    /// player enters it.
    pub fn zone_level(&self, zone: GlobalFormId) -> u16 {
        let level = self.zone_look(zone);
        let mut locks = self.leveling.lock();
        if locks.zones.len() < MAX_LOCKS {
            *locks.zones.entry(zone).or_insert(level)
        } else {
            level
        }
    }

    /// `reference`'s zone and level modifier, read once.
    fn level_place(&self, reference: GlobalFormId) -> LevelPlace {
        let places = || {
            self.leveling
                .places
                .lock()
                .unwrap_or_else(|e| e.into_inner())
        };
        if let Some(&p) = places().get(&reference) {
            return p;
        }
        let place = LevelPlace {
            zone: self.reference_zone(reference).map(|z| (z, self.zone(z))),
            level_mod: self.level_mod(reference),
        };
        let mut all = places();
        if all.len() < MAX_LOCKS {
            all.insert(reference, place);
        }
        place
    }

    /// The level `reference` is leveled at, as far as anyone can say now:
    /// kept, or its zone's (the player's outside any). Keeps nothing and
    /// fixes no zone (see the module docs).
    pub fn look_level(&self, reference: GlobalFormId) -> u16 {
        if let Some(l) = self.leveling.kept(reference) {
            return l;
        }
        let place = self.level_place(reference);
        let level = match place.zone {
            Some((z, record)) => self.zone_look_of(z, || record),
            None => self.leveling.player_level(),
        };
        match place.level_mod {
            Some(m) => self.leveling.settings().modified(level, m),
            None => level,
        }
    }

    /// Decides `reference`'s level: what [`World::look_level`] says, kept
    /// from now on. No zone is fixed.
    pub fn keep_level(&self, reference: GlobalFormId) -> u16 {
        self.keep_level_at(reference, self.look_level(reference))
    }

    /// Decides `reference`'s level as `level`, unless one is kept already:
    /// the level its body was drawn at, when its cell was assembled ahead
    /// of the entry. No zone is fixed.
    pub fn keep_level_at(&self, reference: GlobalFormId, level: u16) -> u16 {
        let mut locks = self.leveling.lock();
        if locks.references.len() < MAX_LOCKS {
            *locks.references.entry(reference).or_insert(level)
        } else {
            level
        }
    }

    /// Levels `reference` anew (a vendor chest that restocks): what it
    /// kept is dropped first.
    pub fn relevel_reference(&self, reference: GlobalFormId) -> u16 {
        self.leveling.lock().references.remove(&reference);
        self.keep_level(reference)
    }

    /// `reference` is loaded near the player: its zone is fixed if it was
    /// not, and its level kept.
    pub fn reference_level(&self, reference: GlobalFormId) -> u16 {
        if let Some((z, _)) = self.level_place(reference).zone {
            self.zone_level(z);
        }
        self.keep_level(reference)
    }
}

impl World<'_> {
    /// Whether `reference` resets with its cell: not when its own
    /// encounter zone (`XEZN`) never resets.
    pub fn reference_resets(&self, reference: GlobalFormId) -> bool {
        !self
            .reference_zone(reference)
            .is_some_and(|z| self.zone_never_resets(z))
    }

    /// Whether `zone` has the "never resets" flag.
    fn zone_never_resets(&self, zone: GlobalFormId) -> bool {
        self.zone(zone)
            .is_some_and(|z| z.flags & ECZN_NEVER_RESETS != 0)
    }

    /// The game assembles `cell` (before the actors in it are made): when
    /// it is flagged, or the player has been away for the respawn time, it
    /// resets now (see the module docs). A shown cell does not, nor does
    /// one the player never left unless it is flagged.
    pub fn cell_assembled(&self, cell: GlobalFormId) {
        let now = self.leveling.clock();
        let due = {
            let mut cells = self.leveling.cell_lock();
            if cells.shown.contains(&cell) {
                return;
            }
            let wait = |c: CellLeft| self.leveling.settings().respawn_after(c.cleared);
            // Not while the player is in it (a save made there).
            let forced = cells.flagged.get(&cell) == Some(&false);
            if forced {
                cells.flagged.remove(&cell);
            }
            match cells.left.get_mut(&cell) {
                Some(left) if forced || now - left.hours >= wait(*left) => {
                    // The timer starts over: assembling again at once
                    // (a staged space dropped and made anew) is no reset.
                    left.hours = now;
                    left.cleared = false;
                    Some(forced)
                }
                _ => forced.then_some(true),
            }
        };
        if let Some(forced) = due {
            self.reset_cell(cell, forced);
        }
    }

    /// `Cell.Reset`: `cell` resets the next time the player enters it,
    /// whether or not its zone ever does (CK wiki "Reset - Cell"). One he
    /// is in waits until he has left. An exterior cell is not flagged (CK
    /// wiki "Cell Reset").
    pub fn flag_cell_reset(&self, cell: GlobalFormId) {
        if !matches!(self.cell_space(cell), Some(CellSpace::Interior)) {
            return;
        }
        let mut cells = self.leveling.cell_lock();
        let inside = cells.shown.contains(&cell);
        if cells.flagged.len() < MAX_LOCKS || cells.flagged.contains_key(&cell) {
            cells.flagged.insert(cell, inside);
        }
    }

    /// `cell` is shown to the player: its timer stops, and its encounter
    /// zone is fixed if it was not.
    pub fn cell_shown(&self, cell: GlobalFormId) {
        {
            let mut cells = self.leveling.cell_lock();
            cells.left.remove(&cell);
            if let Some(inside) = cells.flagged.get_mut(&cell) {
                *inside = true;
            }
            if cells.shown.len() < MAX_LOCKS {
                cells.shown.insert(cell);
            }
        }
        if let Some(zone) = self.cell_zone(cell) {
            self.zone_level(zone);
        }
    }

    /// `cell` is hidden: its timer starts at the game clock, and it is
    /// `cleared` when every hostile actor in it was dead.
    pub fn cell_hidden(&self, cell: GlobalFormId, cleared: bool) {
        let now = self.leveling.clock();
        let mut cells = self.leveling.cell_lock();
        cells.shown.remove(&cell);
        if let Some(inside) = cells.flagged.get_mut(&cell) {
            *inside = false;
        }
        if cells.left.len() < MAX_LOCKS || cells.left.contains_key(&cell) {
            cells.left.insert(
                cell,
                CellLeft {
                    hours: now,
                    cleared,
                },
            );
        }
    }

    /// `Location.SetCleared`: the cells of `location` left so far were
    /// cleared, or not.
    pub fn cells_of_location_cleared(&self, location: GlobalFormId, cleared: bool) {
        // The locations are read with no lock held.
        let left: Vec<GlobalFormId> = self.leveling.cell_lock().left.keys().copied().collect();
        let mine: Vec<GlobalFormId> = left
            .into_iter()
            .filter(|&c| self.cell_location(c) == Some(location))
            .collect();
        let mut cells = self.leveling.cell_lock();
        for cell in mine {
            if let Some(l) = cells.left.get_mut(&cell) {
                l.cleared = cleared;
            }
        }
    }

    /// Drops the levels kept for the references of `cell` and its zone's
    /// lock, as the module docs say, and lists them.
    /// A `forced` reset passes over the cell's own zone never resetting; a
    /// reference of another such zone stays all the same.
    fn reset_cell(&self, cell: GlobalFormId, forced: bool) {
        let zone = self.cell_zone(cell);
        if !forced && zone.is_some_and(|z| self.zone_never_resets(z)) {
            return;
        }
        // Only a reference's own `XEZN` differs from the cell's zone.
        let stays = |r| {
            let own = self.form_field(r, b"XEZN");
            own.is_some_and(|z| !(forced && Some(z) == zone) && self.zone_never_resets(z))
        };
        let mut refs = self.cell_residents(cell);
        refs.retain(|&r| !stays(r));
        let kept: Vec<GlobalFormId> = {
            let locks = self.leveling.lock();
            refs.iter()
                .copied()
                .filter(|r| locks.references.contains_key(r))
                .collect()
        };
        let mut zones: BTreeSet<GlobalFormId> = zone.into_iter().collect();
        let mut dropped = Vec::new();
        for r in kept {
            zones.extend(self.reference_zone(r));
            dropped.push(r);
        }
        // Placed leveled items are rolled anew, but for those that no
        // reset takes from where they lie: "No Respawn" and persistent
        // ones keep what they show (the runtime keeps their item too).
        let stays_put = |&r: &GlobalFormId| {
            let flags = self.with_record(r, |info, _| info.flags);
            flags
                .and_then(Result::ok)
                .is_some_and(|f| f & (NO_RESPAWN | PERSISTENT) != 0)
        };
        let rolled: Vec<GlobalFormId> = refs.iter().copied().filter(|r| !stays_put(r)).collect();
        {
            let mut locks = self.leveling.lock();
            for r in &rolled {
                if let Some(roll) = locks.rolls.get_mut(r).filter(|r| !r.pinned && r.count > 0) {
                    *roll = PlacedRoll {
                        generation: roll.generation.wrapping_add(1),
                        ..PlacedRoll::default()
                    };
                }
            }
        }
        // A zone another shown cell is in keeps its level.
        let shown: Vec<GlobalFormId> = self
            .leveling
            .cell_lock()
            .shown
            .iter()
            .copied()
            .filter(|&c| c != cell)
            .collect();
        let busy: BTreeSet<GlobalFormId> = shown
            .into_iter()
            .filter_map(|c| self.cell_zone(c))
            .collect();
        {
            let mut locks = self.leveling.lock();
            for r in &dropped {
                locks.references.remove(r);
            }
            for z in zones.difference(&busy) {
                locks.zones.remove(z);
            }
        }
        let mut cells = self.leveling.cell_lock();
        if cells.resets.cells.len() < MAX_LOCKS {
            cells.resets.cells.push(cell);
        }
        let room = MAX_LOCKS.saturating_sub(cells.resets.references.len());
        cells
            .resets
            .references
            .extend(dropped.into_iter().take(room));
        let room = MAX_LOCKS.saturating_sub(cells.resets.contents.len());
        cells.resets.contents.extend(refs.into_iter().take(room));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::leveling_fixture::*;

    fn world() -> std::sync::Arc<World<'static>> {
        let w = leveling_world().expect("world");
        w.leveling().set_settings(LevelSettings::from_world(&w));
        w
    }

    #[test]
    fn two_worlds_over_one_index_keep_their_own_levels() {
        let one = world();
        let two = World::over(std::sync::Arc::clone(&one.index));
        one.leveling().set_player_level(20);
        one.cell_shown(lid(CAVE));
        assert_eq!(one.reference_level(lid(CAVE_EASY)), 10);
        // The other has kept nothing and locked no zone, and picks at its
        // own level and settings.
        assert!(two.leveling().locks().zones.is_empty());
        assert!(two.leveling().shown_cells().is_empty());
        assert_eq!(two.leveling().settings(), LevelSettings::default());
        two.leveling().set_player_level(30);
        // Easy by the default setting (0.33), not the other's 0.5.
        assert_eq!(two.reference_level(lid(CAVE_EASY)), 9);
        assert_eq!(two.reference_level(lid(FIELD_NONE)), 30);
        assert_eq!(one.leveling().player_level(), 20);
    }

    #[test]
    fn a_reference_in_a_zone_that_never_resets_does_not_reset() {
        let w = world();
        assert!(w.reference_resets(lid(CAVE_PLAIN)));
        assert!(!w.reference_resets(lid(CAVE_PINNED)));
        // A reset lists every reference of the cell for the runtime.
        w.cell_hidden(lid(CRYPT), false);
        w.leveling().set_clock(HOURS as f64);
        w.cell_assembled(lid(CRYPT));
        let r = w.leveling().take_resets();
        assert_eq!(r.cells, [lid(CRYPT)]);
        assert_eq!(r.contents, [lid(CRYPT_GHOUL)]);
    }

    #[test]
    fn a_zone_level_is_the_players_within_its_bounds() {
        let z = Zone {
            location: None,
            min_level: 6,
            max_level: 20,
            flags: 0,
        };
        assert_eq!(z.level_for(1), 6);
        assert_eq!(z.level_for(10), 10);
        assert_eq!(z.level_for(30), 20);
        let open = Zone { max_level: 0, ..z };
        assert_eq!(open.level_for(50), 50);
        let matching = Zone {
            flags: ECZN_MATCH_PC_BELOW_MIN,
            ..z
        };
        assert_eq!(matching.level_for(3), 3);
        assert_eq!(matching.level_for(8), 8);
    }

    #[test]
    fn the_settings_are_the_load_orders_and_skyrims_without_them() {
        let w = world();
        let s = w.leveling().settings();
        assert_eq!(
            (s.easy, s.medium, s.hard, s.very_hard),
            (0.5, 0.75, 1.5, 2.0)
        );
        assert_eq!((s.respawn_hours, s.respawn_cleared_hours), (100.0, 300.0));
        let d = LevelSettings::default();
        assert_eq!(
            (d.easy, d.medium, d.hard, d.very_hard),
            (0.33, 0.67, 1.0, 1.25)
        );
        assert_eq!((d.respawn_hours, d.respawn_cleared_hours), (240.0, 720.0));
        // A load order that sets none (the doors plugin): the defaults.
        let doors = crate::testutil::doors_world().expect("world");
        assert_eq!(LevelSettings::from_world(&doors), d);
    }

    #[test]
    fn a_level_modifier_scales_the_level_a_reference_is_made_at() {
        let w = world();
        w.leveling().set_player_level(20);
        let at = |r| w.reference_level(lid(r));
        // Outside the modifiers: the zone's level, which is the player's.
        assert_eq!(at(CAVE_PLAIN), 20);
        assert_eq!(at(CAVE_EASY), 10);
        assert_eq!(at(CAVE_HARD), 30);
        assert_eq!(at(FIELD_MEDIUM), 15);
        assert_eq!(at(FIELD_VERY_HARD), 40);
        // None, and a value that is no modifier, leave the level alone.
        assert_eq!(at(FIELD_NONE), 20);
        assert_eq!(at(FIELD_ODD), 20);
        assert_eq!(w.level_mod(lid(CAVE_EASY)), Some(LevelMod::Easy));
        assert_eq!(w.level_mod(lid(FIELD_NONE)), Some(LevelMod::None));
        assert_eq!(w.level_mod(lid(FIELD_ODD)), None);
        assert_eq!(w.level_mod(lid(CAVE_PLAIN)), None);
        // The level is kept: a new player level does not change it.
        w.leveling().set_player_level(40);
        assert_eq!(at(CAVE_EASY), 10);
    }

    #[test]
    fn a_modified_level_is_at_least_one() {
        let s = LevelSettings::default();
        assert_eq!(s.modified(1, LevelMod::Easy), 1);
        assert_eq!(s.modified(3, LevelMod::Easy), 1);
        assert_eq!(s.modified(100, LevelMod::Easy), 33);
        assert_eq!(s.modified(100, LevelMod::VeryHard), 125);
        assert_eq!(s.modified(0, LevelMod::None), 1);
        let huge = LevelSettings {
            very_hard: f32::MAX,
            ..s
        };
        assert_eq!(huge.modified(60_000, LevelMod::VeryHard), u16::MAX);
        assert_eq!(LevelMod::from_raw(5), None);
    }

    /// Level every actor of the plugin at the player's `level`.
    fn level_all(w: &World<'_>, level: u16) {
        w.leveling().set_player_level(level);
        for r in [
            CAVE_PLAIN,
            CAVE_EASY,
            CAVE_HARD,
            CAVE_PINNED,
            CRYPT_GHOUL,
            SHRINE_MONK,
        ] {
            w.reference_level(lid(r));
        }
    }

    #[test]
    fn a_cell_resets_after_the_respawn_hours_and_levels_its_actors_anew() {
        let w = world();
        level_all(&w, 10);
        assert_eq!(w.leveling().locks().zones.len(), 2);
        // The player is in the cave, then leaves at hour 50.
        w.cell_shown(lid(CAVE));
        w.leveling().set_clock(50.0);
        w.cell_hidden(lid(CAVE), false);
        w.leveling().set_player_level(30);
        // Back after 99 hours: not yet.
        w.leveling().set_clock(149.0);
        w.cell_assembled(lid(CAVE));
        assert_eq!(w.leveling().take_resets(), Resets::default());
        assert_eq!(w.reference_level(lid(CAVE_PLAIN)), 10);
        // After 100: reset. The actors level at the player's 30; the one
        // whose own zone never resets keeps its 10.
        w.leveling().set_clock(150.0);
        w.cell_assembled(lid(CAVE));
        let resets = w.leveling().take_resets();
        assert_eq!(resets.cells, [lid(CAVE)]);
        let mut refs = resets.references;
        refs.sort();
        assert_eq!(refs, [lid(CAVE_PLAIN), lid(CAVE_EASY), lid(CAVE_HARD)]);
        assert_eq!(w.reference_level(lid(CAVE_PLAIN)), 30);
        assert_eq!(w.reference_level(lid(CAVE_EASY)), 15);
        assert_eq!(w.reference_level(lid(CAVE_HARD)), 45);
        assert_eq!(w.reference_level(lid(CAVE_PINNED)), 10);
        // Another cell in the zone was not touched.
        assert_eq!(w.reference_level(lid(CRYPT_GHOUL)), 10);
        // Assembling it again at once is no second reset.
        w.cell_assembled(lid(CAVE));
        assert_eq!(w.leveling().take_resets(), Resets::default());
    }

    #[test]
    fn a_persistent_reference_stands_in_the_cell_its_record_places_it_in() {
        let w = world();
        // Its cell is the worldspace's persistent cell, but it stands in
        // the grid cell its position falls in.
        assert_eq!(
            w.reference_cell(lid(WILDS_WOLF)),
            Some(lid(WILDS_PERSISTENT))
        );
        assert_eq!(
            w.reference_home_cell(lid(WILDS_WOLF)),
            Some(lid(WILDS_HOME))
        );
        assert_eq!(
            w.reference_home_cell(lid(WILDS_STELE)),
            Some(lid(WILDS_WARD))
        );
        // Where no cell is defined, it stays in the persistent cell.
        assert_eq!(
            w.reference_home_cell(lid(WILDS_LOST)),
            Some(lid(WILDS_PERSISTENT))
        );
        // Anything else stands where it is placed.
        assert_eq!(
            w.reference_home_cell(lid(WILDS_CAMPER)),
            Some(lid(WILDS_HOME))
        );
        assert_eq!(w.reference_home_cell(lid(LAIR_GUARD)), Some(lid(LAIR)));
        assert_eq!(w.reference_home_cell(lid(BANDIT)), None);
        // The cell lists them with its own references.
        let home = w.cell_residents(lid(WILDS_HOME));
        assert!(home.contains(&lid(WILDS_CAMPER)) && home.contains(&lid(WILDS_WOLF)));
        assert!(!home.contains(&lid(WILDS_STELE)));
        assert_eq!(w.cell_residents(lid(WILDS_WARD)), [lid(WILDS_STELE)]);
        assert!(
            w.cell_residents(lid(WILDS_PERSISTENT))
                .contains(&lid(WILDS_LOST))
        );
        assert!(w.cell_residents(lid(LAIR)).contains(&lid(LAIR_GUARD)));
    }

    #[test]
    fn a_persistent_reference_is_in_the_zone_of_the_cell_it_stands_in() {
        let w = world();
        assert_eq!(w.reference_zone(lid(WILDS_WOLF)), Some(lid(ZONE_OPEN)));
        assert_eq!(w.reference_zone(lid(WILDS_STELE)), Some(lid(ZONE_NEVER)));
        assert_eq!(w.reference_zone(lid(WILDS_LOST)), None);
        assert!(w.reference_resets(lid(WILDS_WOLF)));
        assert!(!w.reference_resets(lid(WILDS_STELE)));
        // So it levels at that zone's level.
        w.leveling().set_player_level(8);
        assert_eq!(w.reference_level(lid(WILDS_WOLF)), 8);
        w.leveling().set_player_level(30);
        assert_eq!(w.reference_level(lid(WILDS_WOLF)), 8, "kept");
    }

    #[test]
    fn a_persistent_reference_resets_with_the_cell_it_stands_in() {
        let w = world();
        w.leveling().set_player_level(10);
        for r in [
            WILDS_WOLF,
            WILDS_CAMPER,
            WILDS_LOST,
            WILDS_STELE,
            LAIR_GUARD,
        ] {
            w.reference_level(lid(r));
        }
        w.leveling().set_player_level(30);
        w.cell_hidden(lid(WILDS_HOME), false);
        w.cell_hidden(lid(WILDS_WARD), false);
        w.cell_hidden(lid(LAIR), false);
        w.leveling().set_clock(HOURS as f64);
        // The wolf is in the persistent cell; the cell it stands in is
        // the one that resets, and takes it along.
        w.cell_assembled(lid(WILDS_HOME));
        let r = w.leveling().take_resets();
        assert_eq!(r.cells, [lid(WILDS_HOME)]);
        let mut refs = r.references;
        refs.sort();
        assert_eq!(refs, [lid(WILDS_WOLF), lid(WILDS_CAMPER)]);
        assert!(r.contents.contains(&lid(WILDS_WOLF)));
        assert_eq!(w.reference_level(lid(WILDS_WOLF)), 30);
        // One standing in a cell of a zone that never resets stays.
        w.cell_assembled(lid(WILDS_WARD));
        assert_eq!(w.leveling().take_resets(), Resets::default());
        assert_eq!(w.reference_level(lid(WILDS_STELE)), 10);
        // The persistent cell itself is never assembled as a cell; the
        // reference of an interior's persistent group resets with it.
        w.cell_assembled(lid(LAIR));
        let r = w.leveling().take_resets();
        assert!(r.references.contains(&lid(LAIR_GUARD)));
        assert!(r.contents.contains(&lid(LAIR_GUARD)));
        assert_eq!(
            w.reference_level(lid(WILDS_LOST)),
            10,
            "no cell to reset it"
        );
    }

    #[test]
    fn the_zone_locks_again_at_the_players_level_after_a_reset() {
        let w = world();
        level_all(&w, 10);
        assert_eq!(w.zone_level(lid(ZONE_OPEN)), 10);
        w.cell_hidden(lid(CAVE), false);
        w.cell_hidden(lid(CRYPT), false);
        w.leveling().set_player_level(25);
        // Until a reset the zone keeps its level, whatever the player's.
        assert_eq!(w.zone_level(lid(ZONE_OPEN)), 10);
        w.leveling().set_clock(100.0);
        w.cell_assembled(lid(CAVE));
        assert!(!w.leveling().locks().zones.contains_key(&lid(ZONE_OPEN)));
        assert_eq!(w.zone_level(lid(ZONE_OPEN)), 25);
        // The never-resetting zone's lock stayed.
        assert!(w.leveling().locks().zones.contains_key(&lid(ZONE_NEVER)));
    }

    #[test]
    fn a_zone_another_shown_cell_is_in_keeps_its_level() {
        let w = world();
        level_all(&w, 10);
        // The player is in the crypt (same zone) when the cave resets.
        w.cell_shown(lid(CRYPT));
        w.cell_hidden(lid(CAVE), false);
        w.leveling().set_player_level(25);
        w.leveling().set_clock(100.0);
        w.cell_assembled(lid(CAVE));
        assert_eq!(w.leveling().take_resets().cells, [lid(CAVE)]);
        assert_eq!(w.zone_level(lid(ZONE_OPEN)), 10, "locked while in use");
        // The cave's actors still level anew, at the zone's level.
        assert_eq!(w.reference_level(lid(CAVE_PLAIN)), 10);
    }

    #[test]
    fn a_cleared_cell_waits_the_longer_time() {
        let w = world();
        level_all(&w, 10);
        w.cell_hidden(lid(CAVE), true);
        w.leveling().set_clock(299.0);
        w.cell_assembled(lid(CAVE));
        assert_eq!(w.leveling().take_resets(), Resets::default());
        w.leveling().set_clock(300.0);
        w.cell_assembled(lid(CAVE));
        assert_eq!(w.leveling().take_resets().cells, [lid(CAVE)]);
    }

    #[test]
    fn a_cell_in_a_zone_that_never_resets_never_resets() {
        let w = world();
        level_all(&w, 10);
        w.cell_hidden(lid(SHRINE), true);
        w.leveling().set_player_level(30);
        w.leveling().set_clock(1.0e6);
        w.cell_assembled(lid(SHRINE));
        assert_eq!(w.leveling().take_resets(), Resets::default());
        assert_eq!(w.reference_level(lid(SHRINE_MONK)), 10);
        assert!(w.leveling().locks().zones.contains_key(&lid(ZONE_NEVER)));
    }

    #[test]
    fn a_shown_cell_and_a_cell_never_left_do_not_reset() {
        let w = world();
        level_all(&w, 10);
        w.leveling().set_player_level(30);
        w.leveling().set_clock(1.0e6);
        // Never left: nothing to count from.
        w.cell_assembled(lid(CAVE));
        // Left, then shown again before the time: the timer is gone.
        w.cell_hidden(lid(CAVE), false);
        w.cell_shown(lid(CAVE));
        assert!(w.leveling().cells().is_empty());
        w.leveling().set_clock(2.0e6);
        w.cell_assembled(lid(CAVE));
        assert_eq!(w.leveling().take_resets(), Resets::default());
        assert_eq!(w.reference_level(lid(CAVE_PLAIN)), 10);
    }

    #[test]
    fn the_cell_timers_are_kept_and_restored_but_not_what_is_shown() {
        let w = world();
        w.leveling().set_clock(12.5);
        w.cell_shown(lid(CRYPT));
        w.cell_hidden(lid(CAVE), true);
        let left = w.leveling().cells();
        assert_eq!(
            left.get(&lid(CAVE)),
            Some(&CellLeft {
                hours: 12.5,
                cleared: true
            })
        );
        assert_eq!(w.leveling().shown_cells(), [lid(CRYPT)]);
        let other = world();
        other
            .leveling()
            .restore_cells(left.clone(), BTreeMap::new());
        assert_eq!(other.leveling().cells(), left);
        assert!(other.leveling().shown_cells().is_empty());
        assert_eq!(other.leveling().take_resets(), Resets::default());
    }
}
