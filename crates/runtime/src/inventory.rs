//! Inventories: what the player carries and has equipped, what the game
//! and scripts gave other references, and what containers and actors
//! hold once their records' contents were moved in.
//!
//! An inventory is a count per item form, how many of those are stolen,
//! and the set of equipped forms. The player's is everything it carries.
//! Any other reference's holds what was added at runtime, and once it is
//! *filled* ([`crate::items`]) what its record gives it (`CNTO`, rolled)
//! too: a container is filled when it is first opened or a script asks
//! what it holds.
//!
//! The runtime does not know what an item is: which slot a form takes,
//! and what equipping it takes off, is the game's to decide
//! (`sky-game`'s `inventory` module). Here an equipped form is only one
//! the holder has at least one of; `EquipItem` from a script is passed
//! on as a request (`take_equip_requests`).
//!
//! Every change is told to the scripts of the holder (`OnItemAdded`,
//! `OnItemRemoved`, `OnObjectEquipped`, `OnObjectUnequipped`, through
//! the filters of `AddInventoryEventFilter`) and of the item's own
//! reference when it has one (`OnContainerChanged`, `OnEquipped`,
//! `OnUnequipped`); they are queued here and sent by the runtime's next
//! update.
//!
//! Sizes are bounded: [`MAX_HOLDERS`] inventories of [`MAX_STACKS`]
//! different items, [`MAX_COUNT`] of each. Past a bound an addition is
//! dropped (or clamped).

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use sky_loadorder::GlobalFormId;

use crate::state::State;

/// Inventories kept at most.
pub const MAX_HOLDERS: usize = 65_536;
/// Different items in one inventory at most.
pub const MAX_STACKS: usize = 4096;
/// Of one item at most.
pub const MAX_COUNT: u32 = 1_000_000;
/// Item references kept with their holder, and dropped references
/// remembered, at most.
pub const MAX_HELD: usize = 65_536;
/// Events waiting for the runtime, notes and equip requests waiting for
/// the game, at most (the oldest go).
pub const MAX_EVENTS: usize = 1024;

/// One holder's items.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inventory {
    /// Item to count (never 0).
    pub items: BTreeMap<GlobalFormId, u32>,
    /// Equipped items; each is in `items`.
    pub equipped: BTreeSet<GlobalFormId>,
    /// How many of an item are stolen (never 0, never more than
    /// `items` has).
    pub stolen: BTreeMap<GlobalFormId, u32>,
    /// The quality level of the best improved item of a stack
    /// ([`crate::smithing`]); filled by [`Runtime::inventory`](crate::Runtime::inventory), saved
    /// with crafting.
    pub tempered: BTreeMap<GlobalFormId, u16>,
}

impl Inventory {
    /// Makes an inventory of saved lists hold what an inventory may: no
    /// zero counts, counts and stacks within the bounds, nothing equipped
    /// or stolen that is not carried.
    pub fn sanitized(
        items: impl IntoIterator<Item = (GlobalFormId, u32)>,
        equipped: impl IntoIterator<Item = GlobalFormId>,
        stolen: impl IntoIterator<Item = (GlobalFormId, u32)>,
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
        for (form, n) in stolen {
            let have = inv.items.get(&form).copied().unwrap_or(0);
            let s = inv.stolen.entry(form).or_insert(0);
            *s = s.saturating_add(n).min(have);
            if *s == 0 {
                inv.stolen.remove(&form);
            }
        }
        inv
    }

    /// How many of `form` are stolen.
    pub fn stolen_count(&self, form: GlobalFormId) -> u32 {
        self.stolen.get(&form).copied().unwrap_or(0)
    }
}

/// What scripts are told of a change ([`crate::inventory`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InventoryEvent {
    /// `OnItemAdded(akBaseItem, aiItemCount, akItemReference,
    /// akSourceContainer)` to the holder.
    Added {
        holder: GlobalFormId,
        form: GlobalFormId,
        count: u32,
        item_ref: Option<GlobalFormId>,
        source: Option<GlobalFormId>,
    },
    /// `OnItemRemoved(akBaseItem, aiItemCount, akItemReference,
    /// akDestContainer)` to the holder.
    Removed {
        holder: GlobalFormId,
        form: GlobalFormId,
        count: u32,
        item_ref: Option<GlobalFormId>,
        dest: Option<GlobalFormId>,
    },
    /// `OnContainerChanged(akNewContainer, akOldContainer)` to the item.
    ContainerChanged {
        item_ref: GlobalFormId,
        new: Option<GlobalFormId>,
        old: Option<GlobalFormId>,
    },
    /// `OnObjectEquipped(akBaseObject, akReference)` (or unequipped) to
    /// the actor, `OnEquipped(akActor)` (or `OnUnequipped`) to the item.
    Equipped {
        actor: GlobalFormId,
        form: GlobalFormId,
        item_ref: Option<GlobalFormId>,
        on: bool,
    },
}

/// Something the player was given or lost that the HUD says ("Iron
/// Sword added"), from a script that did not ask for silence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ItemNote {
    pub form: GlobalFormId,
    pub count: u32,
    pub added: bool,
}

/// How items come or go: from or to which other holder, as which
/// reference, and how many of them are stolen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Move {
    /// The container they come from (an addition) or go to (a removal).
    pub other: Option<GlobalFormId>,
    /// The item's own reference, when it has one.
    pub item_ref: Option<GlobalFormId>,
    /// Of an addition, how many are stolen.
    pub stolen: u32,
}

/// Every inventory, and a number that changes whenever one does.
#[derive(Debug, Default)]
pub(crate) struct Inventories {
    pub(crate) by_holder: HashMap<GlobalFormId, Inventory>,
    /// A new number after every change (and a restore), never one any
    /// runtime of this process had before: a runtime swapped in by a load
    /// is told from the one it replaces. Not game state.
    pub(crate) revision: u64,
    /// Holders whose records' contents were moved in.
    pub(crate) filled: BTreeSet<GlobalFormId>,
    /// What containers roll their leveled lists with (kept with the
    /// game, so a load rolls them the same).
    pub(crate) seed: u64,
    /// Item references taken into an inventory, with their holder: a drop
    /// puts the same reference back.
    pub(crate) held: BTreeMap<GlobalFormId, GlobalFormId>,
    /// References standing for more than one item or for stolen ones
    /// (dropped stacks): count and how many are stolen.
    pub(crate) stacks: BTreeMap<GlobalFormId, (u32, u32)>,
    /// For the runtime's next update; not saved.
    pub(crate) events: VecDeque<InventoryEvent>,
    /// For the game; not saved.
    pub(crate) notes: VecDeque<ItemNote>,
    pub(crate) equip_requests: VecDeque<(GlobalFormId, GlobalFormId, bool)>,
    /// Cells' owners, read once; not saved.
    pub(crate) cell_owners: HashMap<GlobalFormId, Option<GlobalFormId>>,
}

/// A revision no inventory of this process has had (never 0, a fresh
/// runtime's).
pub(crate) fn next_revision() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

fn push_bounded<T>(q: &mut VecDeque<T>, v: T) {
    if q.len() >= MAX_EVENTS {
        q.pop_front();
    }
    q.push_back(v);
}

impl State {
    /// Gives `holder` `count` of `form`; returns how many were added
    /// (fewer at a bound).
    pub fn add_item(&mut self, holder: GlobalFormId, form: GlobalFormId, count: u32) -> u32 {
        self.give(holder, form, count, Move::default())
    }

    /// Gives `holder` `count` of `form` as `how` says; scripts are told.
    pub fn give(&mut self, holder: GlobalFormId, form: GlobalFormId, count: u32, how: Move) -> u32 {
        let added = self.give_quietly(holder, form, count, how.stolen);
        if added > 0 {
            self.queue_inventory_event(InventoryEvent::Added {
                holder,
                form,
                count: added,
                item_ref: how.item_ref,
                source: how.other,
            });
        }
        added
    }

    /// [`State::give`] without telling scripts (a container's contents
    /// moved in from its record).
    pub(crate) fn give_quietly(
        &mut self,
        holder: GlobalFormId,
        form: GlobalFormId,
        count: u32,
        stolen: u32,
    ) -> u32 {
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
        let now = *c;
        if added > 0 {
            let s = stolen.min(added);
            if s > 0 {
                let e = inv.stolen.entry(form).or_insert(0);
                *e = e.saturating_add(s).min(now);
            }
            all.revision = next_revision();
        }
        added
    }

    /// Takes up to `count` of `form` from `holder`; returns how many were
    /// taken. The last one gone, the form is no longer equipped.
    pub fn remove_item(&mut self, holder: GlobalFormId, form: GlobalFormId, count: u32) -> u32 {
        self.take(holder, form, count, Move::default()).0
    }

    /// Takes up to `count` of `form` from `holder`, the ones not stolen
    /// first; returns how many were taken and how many of those were
    /// stolen. Scripts are told; the last one gone, its worn
    /// enchantment leaves the holder.
    pub fn take(
        &mut self,
        holder: GlobalFormId,
        form: GlobalFormId,
        count: u32,
        how: Move,
    ) -> (u32, u32) {
        let all = &mut self.inventories;
        let Some(inv) = all.by_holder.get_mut(&holder) else {
            return (0, 0);
        };
        let Some(c) = inv.items.get_mut(&form) else {
            return (0, 0);
        };
        let taken = count.min(*c);
        let stolen_had = inv.stolen.get(&form).copied().unwrap_or(0);
        let clean = *c - stolen_had;
        let stolen_taken = taken.saturating_sub(clean);
        *c -= taken;
        let left = *c;
        if stolen_taken > 0 {
            let s = stolen_had - stolen_taken;
            if s == 0 {
                inv.stolen.remove(&form);
            } else {
                inv.stolen.insert(form, s);
            }
        }
        if taken > 0 {
            self.trim_tempered(holder, form, left);
        }
        let all = &mut self.inventories;
        let Some(inv) = all.by_holder.get_mut(&holder) else {
            return (0, 0);
        };
        let mut unequipped = false;
        if left == 0 {
            inv.items.remove(&form);
            inv.stolen.remove(&form);
            unequipped = inv.equipped.remove(&form);
        }
        if inv.items.is_empty() {
            all.by_holder.remove(&holder);
        }
        if taken > 0 {
            all.revision = next_revision();
            if unequipped {
                self.queue_inventory_event(InventoryEvent::Equipped {
                    actor: holder,
                    form,
                    item_ref: how.item_ref,
                    on: false,
                });
            }
            self.queue_inventory_event(InventoryEvent::Removed {
                holder,
                form,
                count: taken,
                item_ref: how.item_ref,
                dest: how.other,
            });
            if unequipped {
                self.sync_worn_enchantments(holder);
            }
        }
        (taken, stolen_taken)
    }

    /// Moves up to `count` of `form` from `from` to `to`, stolen ones
    /// staying stolen; returns how many moved. What `to` cannot take
    /// stays with `from`.
    pub fn transfer(
        &mut self,
        from: GlobalFormId,
        to: GlobalFormId,
        form: GlobalFormId,
        count: u32,
    ) -> u32 {
        // Only as many as `to` has room for.
        let room = {
            let all = &self.inventories;
            let full = all.by_holder.len() >= MAX_HOLDERS && !all.by_holder.contains_key(&to);
            let inv = all.by_holder.get(&to);
            let stacks = inv.is_some_and(|i| i.items.len() >= MAX_STACKS)
                && !inv.is_some_and(|i| i.items.contains_key(&form));
            if full || stacks {
                0
            } else {
                MAX_COUNT - inv.and_then(|i| i.items.get(&form)).copied().unwrap_or(0)
            }
        };
        self.crafting.popped.clear();
        let (taken, stolen) = self.take(
            from,
            form,
            count.min(room),
            Move {
                other: Some(to),
                ..Move::default()
            },
        );
        let given = self.give(
            to,
            form,
            taken,
            Move {
                other: Some(from),
                item_ref: None,
                stolen,
            },
        );
        // Improved items keep their improvement.
        self.give_popped(to, form);
        given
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
    /// Scripts are told of a change.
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
            let item_ref = self.held_ref(holder, form);
            self.queue_inventory_event(InventoryEvent::Equipped {
                actor: holder,
                form,
                item_ref,
                on,
            });
            self.sync_worn_enchantments(holder);
        }
        true
    }

    /// The inventory of `holder` (empty when it has none).
    pub fn inventory(&self, holder: GlobalFormId) -> Inventory {
        let mut inv = self
            .inventories
            .by_holder
            .get(&holder)
            .cloned()
            .unwrap_or_default();
        inv.tempered = self
            .crafting
            .tempered
            .range((holder, GlobalFormId::NULL)..)
            .take_while(|((h, _), _)| *h == holder)
            .filter_map(|((_, f), q)| Some((*f, *q.first()?)))
            .collect();
        inv
    }

    /// A reference of `form` that `holder` holds, if any.
    pub(crate) fn held_ref(
        &self,
        holder: GlobalFormId,
        form: GlobalFormId,
    ) -> Option<GlobalFormId> {
        let held = &self.inventories.held;
        if held.is_empty() {
            return None;
        }
        held.iter()
            .filter(|&(_, &h)| h == holder)
            .map(|(&r, _)| r)
            .find(|&r| {
                self.refs
                    .get(&r)
                    .and_then(|s| s.as_ref())
                    .is_some_and(|s| s.base == Some(form))
            })
    }

    pub(crate) fn queue_inventory_event(&mut self, e: InventoryEvent) {
        push_bounded(&mut self.inventories.events, e);
    }

    pub(crate) fn note_item(&mut self, form: GlobalFormId, count: u32, added: bool) {
        if count > 0 {
            push_bounded(&mut self.inventories.notes, ItemNote { form, count, added });
        }
    }

    pub(crate) fn request_equip(&mut self, actor: GlobalFormId, form: GlobalFormId, on: bool) {
        push_bounded(&mut self.inventories.equip_requests, (actor, form, on));
    }

    /// What the HUD is to say of items scripts gave or took, oldest
    /// first.
    pub fn take_item_notes(&mut self) -> Vec<ItemNote> {
        self.inventories.notes.drain(..).collect()
    }

    /// `EquipItem`/`UnequipItem` from scripts: actor, item, on. The item
    /// is in the actor's inventory already.
    pub fn take_equip_requests(&mut self) -> Vec<(GlobalFormId, GlobalFormId, bool)> {
        self.inventories.equip_requests.drain(..).collect()
    }
}
