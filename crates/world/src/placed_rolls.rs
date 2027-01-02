//! Placed items whose base is a leveled list: the reference names a
//! dummy base and the list in `XLIB` (xEdit `wbDefinitionsTES5.pas`,
//! "Leveled Item Base Object"; CK wiki "LeveledItem": the item the list
//! gives replaces the reference). The masters place 3,369 of them.
//!
//! What a reference rolls to is made the first time it is asked for, at
//! [`World::look_level`] (its encounter zone's level), and kept with the
//! levels, so a save holds it. A cell reset forgets it and the next roll
//! is another; one pinned (the player took or dropped the reference and
//! it stays his) is not forgotten. `XCNT` is the count the list is asked
//! for, and of several forms the first is the reference's: both
//! TODO(unverified). A list's chance none global is read from its record;
//! a script's later value of it is not seen here (TODO(unverified)), nor
//! what `LeveledItem.AddForm` added.

use sky_esp::Subrecords;
use sky_loadorder::GlobalFormId;
use sky_records::{RecordView, Refr};

use crate::World;
use crate::actors::mix;
use crate::items::{LeveledItems, MAX_ROLLED, resolve_items};
use crate::leveling::MAX_LOCKS;

/// What a placed leveled reference rolled to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PlacedRoll {
    /// None: the list gave nothing (its chance none).
    pub item: Option<GlobalFormId>,
    /// How many of it; 0: to be rolled again (the cell reset).
    pub count: u32,
    /// How often a reset rolled it anew.
    pub generation: u32,
    /// The reference stays the player's: no reset rolls it again.
    pub pinned: bool,
}

impl PlacedRoll {
    /// Whether a save may hold this: a count a roll can give, and no item
    /// while there is none to give.
    pub fn check(&self) -> Result<(), String> {
        if self.count > MAX_ROLLED || (self.count == 0 && self.item.is_some()) {
            return Err(format!("a placed roll of {} items", self.count));
        }
        Ok(())
    }
}

impl World<'_> {
    /// The list of `XLIB` and the count of `XCNT` (1 without) of a placed
    /// reference.
    fn placed_list(&self, reference: GlobalFormId) -> Option<(GlobalFormId, i32)> {
        let order = self.load_order();
        self.with_record(reference, |info, body| {
            let r = Refr::decode(body, false).ok()?.0;
            let list = r.leveled_item?.resolve(order, info.plugin).ok()?;
            Some((list, r.item_count.filter(|&n| n > 0).unwrap_or(1)))
        })?
        .ok()
        .flatten()
    }

    /// What `reference` rolls to at its `generation`, keeping nothing;
    /// None when it is no leveled reference.
    pub fn roll_placed(&self, reference: GlobalFormId, generation: u32) -> Option<PlacedRoll> {
        let (list, count) = self.placed_list(reference)?;
        let seed = mix(self.leveling().roll_seed() ^ reference.0 ^ (u64::from(generation) << 40));
        let lists = |id| {
            let mut l: LeveledItems = self.leveled_items(id)?;
            if let Some(g) = l.chance_none_global.and_then(|g| self.global_value(g)) {
                // `as` saturates; NaN gives 0.
                l.chance_none = g.clamp(0.0, 100.0) as u8;
            }
            Some(l)
        };
        let level = self.look_level(reference);
        let out = resolve_items(&lists, &[(list, count)], level, seed);
        let (item, count) = match out.first() {
            Some(&(item, n)) => (Some(item), n),
            None => (None, 1),
        };
        Some(PlacedRoll {
            item,
            count,
            generation,
            pinned: false,
        })
    }

    /// What `reference` rolled to, made and kept if it was not; None when
    /// it is no leveled reference.
    pub fn placed_roll(&self, reference: GlobalFormId) -> Option<PlacedRoll> {
        let kept = self.leveling().roll(reference);
        if let Some(r) = kept.filter(|r| r.count > 0) {
            return Some(r);
        }
        let made = self.roll_placed(reference, kept.map_or(0, |r| r.generation))?;
        self.leveling().keep_roll(reference, made, MAX_LOCKS);
        Some(made)
    }

    /// The value of the global `id` as its record has it.
    fn global_value(&self, id: GlobalFormId) -> Option<f32> {
        self.with_record(id, |info, body| {
            if info.signature.0 != *b"GLOB" {
                return None;
            }
            let value = Subrecords::new(body.data())
                .flatten()
                .find(|s| s.signature.0 == *b"FLTV")?;
            Some(f32::from_le_bytes(value.data.try_into().ok()?))
        })?
        .ok()
        .flatten()
    }
}
