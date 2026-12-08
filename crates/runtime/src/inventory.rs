//! Inventories: what the player carries and has equipped, and what the
//! game added to other references (the arrows stuck in an actor).
//!
//! An inventory is a count per item form plus the set of equipped forms.
//! The player's is everything it carries. Any other reference's holds
//! only what was added at runtime: what its record gives it (`CNTO`, the
//! outfit) is not here.
//!
//! The runtime does not know what an item is: which slot a form takes,
//! and what equipping it takes off, is the game's to decide
//! (`sky-game`'s `inventory` module). Here an equipped form is only one
//! the holder has at least one of.
//!
//! Sizes are bounded: [`MAX_HOLDERS`] inventories of [`MAX_STACKS`]
//! different items, [`MAX_COUNT`] of each. Past a bound an addition is
//! dropped (or clamped).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use sky_loadorder::GlobalFormId;

use crate::state::State;

/// Inventories kept at most.
pub const MAX_HOLDERS: usize = 65_536;
/// Different items in one inventory at most.
pub const MAX_STACKS: usize = 4096;
/// Of one item at most.
pub const MAX_COUNT: u32 = 1_000_000;

/// One holder's items.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inventory {
    /// Item to count (never 0).
    pub items: BTreeMap<GlobalFormId, u32>,
    /// Equipped items; each is in `items`.
    pub equipped: BTreeSet<GlobalFormId>,
}

impl Inventory {
    /// Makes an inventory of saved lists hold what an inventory may: no
    /// zero counts, counts and stacks within the bounds, nothing equipped
    /// that is not carried.
    pub fn sanitized(
        items: impl IntoIterator<Item = (GlobalFormId, u32)>,
        equipped: impl IntoIterator<Item = GlobalFormId>,
    ) -> Inventory {
        let mut inv = Inventory::default();
        for (form, count) in items {
            if count == 0 {
                continue;
            }
            if inv.items.len() >= MAX_STACKS && !inv.items.contains_key(&form) {
                continue;
            }
            let c = inv.items.entry(form).or_insert(0);
            *c = c.saturating_add(count).min(MAX_COUNT);
        }
        inv.equipped = equipped
            .into_iter()
            .filter(|f| inv.items.contains_key(f))
            .collect();
        inv
    }
}

/// Every inventory, and a number that changes whenever one does.
#[derive(Debug, Default)]
pub(crate) struct Inventories {
    pub(crate) by_holder: HashMap<GlobalFormId, Inventory>,
    /// A new number after every change (and a restore), never one any
    /// runtime of this process had before: a runtime swapped in by a load
    /// is told from the one it replaces. Not game state.
    pub(crate) revision: u64,
}

/// A revision no inventory of this process has had (never 0, a fresh
/// runtime's).
pub(crate) fn next_revision() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl State {
    /// Gives `holder` `count` of `form`; returns how many were added
    /// (fewer at a bound).
    pub fn add_item(&mut self, holder: GlobalFormId, form: GlobalFormId, count: u32) -> u32 {
        if count == 0 {
            return 0;
        }
        let all = &mut self.inventories;
        if all.by_holder.len() >= MAX_HOLDERS && !all.by_holder.contains_key(&holder) {
            return 0;
        }
        let inv = all.by_holder.entry(holder).or_default();
        if inv.items.len() >= MAX_STACKS && !inv.items.contains_key(&form) {
            return 0;
        }
        let c = inv.items.entry(form).or_insert(0);
        let before = *c;
        *c = c.saturating_add(count).min(MAX_COUNT);
        let added = *c - before;
        if added > 0 {
            all.revision = next_revision();
        }
        added
    }

    /// Takes up to `count` of `form` from `holder`; returns how many were
    /// taken. The last one gone, the form is no longer equipped.
    pub fn remove_item(&mut self, holder: GlobalFormId, form: GlobalFormId, count: u32) -> u32 {
        let all = &mut self.inventories;
        let Some(inv) = all.by_holder.get_mut(&holder) else {
            return 0;
        };
        let Some(c) = inv.items.get_mut(&form) else {
            return 0;
        };
        let taken = count.min(*c);
        *c -= taken;
        if *c == 0 {
            inv.items.remove(&form);
            inv.equipped.remove(&form);
        }
        if inv.items.is_empty() {
            all.by_holder.remove(&holder);
        }
        if taken > 0 {
            all.revision = next_revision();
        }
        taken
    }

    /// How many of `form` `holder` has.
    pub fn item_count(&self, holder: GlobalFormId, form: GlobalFormId) -> u32 {
        self.inventories
            .by_holder
            .get(&holder)
            .and_then(|i| i.items.get(&form))
            .copied()
            .unwrap_or(0)
    }

    /// Equips (or takes off) `form`; false when `holder` has none of it.
    pub fn set_equipped(&mut self, holder: GlobalFormId, form: GlobalFormId, on: bool) -> bool {
        let all = &mut self.inventories;
        let Some(inv) = all.by_holder.get_mut(&holder) else {
            return false;
        };
        if !inv.items.contains_key(&form) {
            return false;
        }
        let changed = if on {
            inv.equipped.insert(form)
        } else {
            inv.equipped.remove(&form)
        };
        if changed {
            all.revision = next_revision();
        }
        true
    }

    /// The inventory of `holder` (empty when it has none).
    pub fn inventory(&self, holder: GlobalFormId) -> Inventory {
        self.inventories
            .by_holder
            .get(&holder)
            .cloned()
            .unwrap_or_default()
    }
}
