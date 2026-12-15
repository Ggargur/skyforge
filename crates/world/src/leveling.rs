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
//! set the first time something in it is leveled: the player's level,
//! at least the minimum (unless "Match PC below minimum level" is set
//! and the player is below it) and at most the maximum. Then it stays.
//!
//! A reference is in the zone its `XEZN` names, else its cell's `XEZN`,
//! else the zone of its cell's location (`XLCN`) or of the nearest
//! parent location (`LCTN` `PNAM`) that has one. TODO(unverified): the
//! location fallback and its order; resetting a zone (the "never
//! resets" flag is read, but nothing resets yet).
//!
//! # References
//!
//! A leveled reference (a leveled actor, an NPC that scales with the
//! player, its leveled outfit and inventory) is made at the level of
//! its zone, or the player's level outside any, the first time it is
//! asked for; that level is kept for it, so it looks and fights the same
//! after the player levels up, as the game keeps a leveled actor until
//! its cell resets. TODO(unverified): cells never reset here, so a
//! reference keeps its first level for good.
//!
//! The kept levels are saved by the runtime ([`Leveling::locks`],
//! [`Leveling::restore`]).

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU16, Ordering};

use sky_esp::Subrecords;
use sky_loadorder::GlobalFormId;
use sky_records::FormRef;

use crate::World;

/// `ECZN` flag: the zone matches a player below its minimum level.
pub const ECZN_MATCH_PC_BELOW_MIN: u8 = 0x02;
/// `ECZN` flag: the zone never resets.
pub const ECZN_NEVER_RESETS: u8 = 0x01;
/// Kept levels at most (zones and references each).
pub const MAX_LOCKS: usize = 1 << 20;
/// Parent locations followed at most.
const MAX_PARENTS: usize = 16;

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
}

/// The player's level and the kept levels, shared by everything that
/// levels (see the module docs).
#[derive(Debug)]
pub struct Leveling {
    player: AtomicU16,
    locks: Mutex<LevelLocks>,
    /// Location to its zone, built on first use.
    by_location: std::sync::OnceLock<HashMap<GlobalFormId, GlobalFormId>>,
}

impl Default for Leveling {
    fn default() -> Self {
        Leveling {
            player: AtomicU16::new(1),
            locks: Mutex::new(LevelLocks::default()),
            by_location: std::sync::OnceLock::new(),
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

    /// The level kept for `reference`, if it was leveled already.
    pub fn kept(&self, reference: GlobalFormId) -> Option<u16> {
        self.lock().references.get(&reference).copied()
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

    /// The encounter zone `reference` is in (see the module docs).
    pub fn reference_zone(&self, reference: GlobalFormId) -> Option<GlobalFormId> {
        if let Some(z) = self.form_field(reference, b"XEZN") {
            return Some(z);
        }
        let cell = self.reference_cell(reference)?;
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

    /// The level of encounter zone `zone`: kept, or set now from the
    /// player's level.
    pub fn zone_level(&self, zone: GlobalFormId) -> u16 {
        if let Some(&l) = self.leveling.lock().zones.get(&zone) {
            return l;
        }
        let player = self.leveling.player_level();
        let level = self.zone(zone).map_or(player, |z| z.level_for(player));
        let mut locks = self.leveling.lock();
        if locks.zones.len() < MAX_LOCKS {
            *locks.zones.entry(zone).or_insert(level)
        } else {
            level
        }
    }

    /// Levels `reference` anew (a vendor chest that restocks): what it
    /// kept is dropped first.
    pub fn relevel_reference(&self, reference: GlobalFormId) -> u16 {
        self.leveling.lock().references.remove(&reference);
        self.reference_level(reference)
    }

    /// The level `reference` is leveled at: kept, or its zone's (the
    /// player's outside any), kept from now on.
    pub fn reference_level(&self, reference: GlobalFormId) -> u16 {
        if let Some(l) = self.leveling.kept(reference) {
            return l;
        }
        let level = match self.reference_zone(reference) {
            Some(z) => self.zone_level(z),
            None => self.leveling.player_level(),
        };
        let mut locks = self.leveling.lock();
        if locks.references.len() < MAX_LOCKS {
            *locks.references.entry(reference).or_insert(level)
        } else {
            level
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
