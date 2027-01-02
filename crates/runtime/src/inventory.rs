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
//! update. A copy that never lay in the world gets one where its form has
//! scripts (`item_scripts.rs`).
//!
//! Sizes are bounded: [`MAX_HOLDERS`] inventories of [`MAX_STACKS`]
//! different items, [`MAX_COUNT`] of each. Past a bound an addition is
//! dropped (or clamped).

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use sky_loadorder::GlobalFormId;
use sky_world::actors::ActorRecords;

use crate::copies::ItemCopy;
pub use crate::magic::{HAND_LEFT, HAND_RIGHT};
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
/// Actors whose taken gear is noted at most ([`Runtime::taken_gear`](crate::Runtime::taken_gear)).
pub const MAX_TAKEN_ACTORS: usize = 8192;
/// Pieces noted as taken from one actor at most.
pub const MAX_TAKEN_PIECES: usize = 64;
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
    /// The quality level of the item of a stack that is worn or in the
    /// right hand, else of its best
    /// ([`crate::smithing`]); filled by [`Runtime::inventory`](crate::Runtime::inventory), saved
    /// with crafting.
    pub tempered: BTreeMap<GlobalFormId, u16>,
    /// What each hand holds ([`HAND_LEFT`], [`HAND_RIGHT`]): an equipped
    /// item, the same one in both only when there are two of it. Which
    /// items go in a hand is the game's to decide. A weapon equipped in
    /// no hand (an older save) is held in the right.
    pub hands: [Option<GlobalFormId>; 2],
    /// How many of an item are quest objects, the player's to keep and
    /// without weight (`quest_objects.rs`; never 0, never more than
    /// `items` has); filled by [`Runtime::inventory`](crate::Runtime::inventory), never saved:
    /// the aliases say it.
    pub quest: BTreeMap<GlobalFormId, u32>,
}

impl Inventory {
    /// How many of the `n` of `form` are not quest objects: what has
    /// weight (UESP "Skyrim:Quest Items") and may be parted with.
    pub fn unbound(&self, form: GlobalFormId, n: u32) -> u32 {
        n.saturating_sub(self.quest.get(&form).copied().unwrap_or(0))
    }

    /// Makes an inventory of saved lists hold what an inventory may: no
    /// zero counts, counts and stacks within the bounds, nothing equipped
    /// or stolen that is not carried.
    pub fn sanitized(
        items: impl IntoIterator<Item = (GlobalFormId, u32)>,
        equipped: impl IntoIterator<Item = GlobalFormId>,
        stolen: impl IntoIterator<Item = (GlobalFormId, u32)>,
        hands: [Option<GlobalFormId>; 2],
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
        inv.hands = hands;
        inv.fix_hands();
        inv
    }

    /// Empties the hands that hold what is not equipped, and the left
    /// one when it holds the right one's item and there is one of it.
    /// Returns whether a hand changed.
    pub(crate) fn fix_hands(&mut self) -> bool {
        let before = self.hands;
        for h in &mut self.hands {
            if h.is_some_and(|f| !self.equipped.contains(&f)) {
                *h = None;
            }
        }
        if let [Some(l), Some(r)] = self.hands
            && l == r
            && self.items.get(&l).copied().unwrap_or(0) < 2
        {
            self.hands[HAND_LEFT] = None;
        }
        self.hands != before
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
    /// The item's reference is destroyed: it leaves the game.
    Gone { item_ref: GlobalFormId },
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

/// One holder's items ([`crate::inventory`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InventorySnapshot {
    pub holder: GlobalFormId,
    /// Item and count, by item.
    pub items: Vec<(GlobalFormId, u32)>,
    /// Equipped items, sorted.
    pub equipped: Vec<GlobalFormId>,
    /// How many of an item are stolen, by item.
    pub stolen: Vec<(GlobalFormId, u32)>,
    /// What each hand holds (left, right).
    pub hands: [Option<GlobalFormId>; 2],
}

/// Items in the world ([`crate::items`]).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ItemsSnapshot {
    /// Holders whose records' contents were moved in, sorted.
    pub filled: Vec<GlobalFormId>,
    /// What containers roll their leveled lists with.
    pub seed: u64,
    /// Armor, weapons and ammunition actors had the last of taken from
    /// them ([`Runtime::taken_gear`](crate::Runtime::taken_gear)), by
    /// actor and item.
    pub taken: Vec<(GlobalFormId, GlobalFormId)>,
    /// Picked-up references and their holders, by reference.
    pub held: Vec<(GlobalFormId, GlobalFormId)>,
    /// References standing for a stack: count and stolen count, by
    /// reference.
    pub stacks: Vec<(GlobalFormId, u32, u32)>,
    /// What dropped references carry: the copies of their items that are
    /// not plain ([`crate::copies`]), by reference.
    pub dropped: Vec<(GlobalFormId, Vec<ItemCopy>)>,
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
    /// By actor, the armor, weapons and ammunition it had the last of
    /// taken from it, and has not had again while alive.
    pub(crate) taken: BTreeMap<GlobalFormId, BTreeSet<GlobalFormId>>,
    /// Item references taken into an inventory, with their holder: a drop
    /// puts the same reference back.
    pub(crate) held: BTreeMap<GlobalFormId, GlobalFormId>,
    /// References standing for more than one item or for stolen ones
    /// (dropped stacks): count and how many are stolen.
    pub(crate) stacks: BTreeMap<GlobalFormId, (u32, u32)>,
    /// The copies of what lies dropped, to go to whoever picks it up.
    pub(crate) dropped: BTreeMap<GlobalFormId, Vec<ItemCopy>>,
    /// For the runtime's next update; not saved.
    pub(crate) events: VecDeque<InventoryEvent>,
    /// For the game; not saved.
    pub(crate) notes: VecDeque<ItemNote>,
    pub(crate) equip_requests: VecDeque<(GlobalFormId, GlobalFormId, bool)>,
    /// What the game says each NPC holds in its hands (its gear, which is
    /// not in its inventory); not saved: the game says it again.
    pub(crate) gear_hands: HashMap<GlobalFormId, [Option<GlobalFormId>; 2]>,
    /// Cells' owners, read once; not saved.
    pub(crate) cell_owners: HashMap<GlobalFormId, Option<(GlobalFormId, Option<i32>)>>,
}

/// A revision no inventory of this process has had (never 0, a fresh
/// runtime's).
pub(crate) fn next_revision() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl Inventories {
    /// What a save keeps of the inventories and of the items in the
    /// world, the holders sorted ([`InventorySnapshot`],
    /// [`ItemsSnapshot`]).
    pub(crate) fn snapshot(&self) -> (Vec<InventorySnapshot>, ItemsSnapshot) {
        let Inventories {
            by_holder,
            // A counter for the host, not game state.
            revision: _,
            filled,
            seed,
            taken,
            held,
            stacks,
            dropped,
            // Sent at the next update, or for the game to take; a load
            // starts without them.
            events: _,
            notes: _,
            equip_requests: _,
            // Read from the records again.
            cell_owners: _,
            // The game says it again.
            gear_hands: _,
        } = self;
        let items = ItemsSnapshot {
            filled: filled.iter().copied().collect(),
            seed: *seed,
            taken: taken
                .iter()
                .flat_map(|(&a, forms)| forms.iter().map(move |&f| (a, f)))
                .collect(),
            held: held.iter().map(|(&r, &h)| (r, h)).collect(),
            stacks: stacks.iter().map(|(&r, &(n, s))| (r, n, s)).collect(),
            dropped: dropped.iter().map(|(&r, c)| (r, c.clone())).collect(),
        };
        let mut inventories: Vec<_> = by_holder
            .iter()
            .map(|(&holder, inv)| {
                let Inventory {
                    items,
                    equipped,
                    stolen,
                    // Saved with crafting.
                    tempered: _,
                    hands,
                    quest: _,
                } = inv;
                InventorySnapshot {
                    holder,
                    items: items.iter().map(|(&f, &c)| (f, c)).collect(),
                    equipped: equipped.iter().copied().collect(),
                    stolen: stolen.iter().map(|(&f, &c)| (f, c)).collect(),
                    hands: *hands,
                }
            })
            .collect();
        inventories.sort_unstable_by_key(|i| i.holder);
        (inventories, items)
    }

    /// Puts a save's inventories and items back.
    pub(crate) fn restore(&mut self, inventories: &[InventorySnapshot], items: &ItemsSnapshot) {
        // A save is untrusted: counts and stacks within the bounds,
        // nothing equipped that is not carried.
        self.by_holder = inventories
            .iter()
            .take(MAX_HOLDERS)
            .map(|i| {
                (
                    i.holder,
                    Inventory::sanitized(
                        i.items.iter().copied(),
                        i.equipped.iter().copied(),
                        i.stolen.iter().copied(),
                        i.hands,
                    ),
                )
            })
            .filter(|(_, inv)| !inv.items.is_empty())
            .collect();
        self.revision = next_revision();
        // What the game left behind had not yet told its scripts.
        self.events.clear();
        let max = MAX_HELD;
        self.filled = items.filled.iter().copied().take(MAX_HOLDERS).collect();
        self.seed = items.seed;
        self.taken.clear();
        for &(actor, form) in &items.taken {
            if self.taken.len() < MAX_TAKEN_ACTORS || self.taken.contains_key(&actor) {
                let forms = self.taken.entry(actor).or_default();
                if forms.len() < MAX_TAKEN_PIECES {
                    forms.insert(form);
                }
            }
        }
        self.held = items.held.iter().copied().take(max).collect();
        self.stacks = items
            .stacks
            .iter()
            .filter(|s| s.1 > 0)
            .map(|&(r, n, s)| (r, (n.min(MAX_COUNT), s.min(n))))
            .take(max)
            .collect();
        self.dropped = items
            .dropped
            .iter()
            .take(max)
            .map(|(r, c)| (*r, c.clone()))
            .collect();
    }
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
            // One whose form has scripts and came as no reference.
            let copy = match how.item_ref {
                Some(_) => None,
                None => self.script_copy(holder, form, added, how.other),
            };
            if let Some(item_ref) = copy {
                self.queue_inventory_event(InventoryEvent::ContainerChanged {
                    item_ref,
                    new: Some(holder),
                    old: how.other,
                });
            }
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
            self.note_given(holder, form);
        }
        added
    }

    /// `actor` had the last of `form` taken from it: noted when it is
    /// something worn or held. Not of a living one a trade or a script's
    /// outfit dressed: what it carries says what it wears.
    fn note_taken(&mut self, actor: GlobalFormId, form: GlobalFormId) {
        use sky_world::items::ItemType;
        let gear = self
            .item_info(form)
            .is_some_and(|i| matches!(i.kind, ItemType::Weapon | ItemType::Armor | ItemType::Ammo));
        if !gear || actor == self.player || !self.is_actor(actor) {
            return;
        }
        let dressed =
            self.followers.dressed.contains(&actor) || self.outfit_pieces(actor).is_some();
        if dressed && self.is_dead(actor) != Some(true) {
            return;
        }
        let taken = &mut self.inventories.taken;
        if taken.len() >= MAX_TAKEN_ACTORS && !taken.contains_key(&actor) {
            return;
        }
        let forms = taken.entry(actor).or_default();
        if forms.len() < MAX_TAKEN_PIECES {
            forms.insert(form);
        }
    }

    /// `holder` got `form`: alive, it has it on again. A body does not
    /// (UESP "Skyrim:Dead Thrall": a thrall equips what was put on it
    /// once raised).
    fn note_given(&mut self, holder: GlobalFormId, form: GlobalFormId) {
        if !self.inventories.taken.contains_key(&holder) || self.is_dead(holder) == Some(true) {
            return;
        }
        if let Some(forms) = self.inventories.taken.get_mut(&holder) {
            forms.remove(&form);
            if forms.is_empty() {
                self.inventories.taken.remove(&holder);
            }
        }
    }

    /// Destroys up to `count` of `form` that `holder` has; returns how
    /// many were taken. The last one gone, the form is no longer
    /// equipped.
    pub fn remove_item(&mut self, holder: GlobalFormId, form: GlobalFormId, count: u32) -> u32 {
        let taken = self.take(holder, form, count, Move::default()).0;
        if taken > 0 && self.item_count(holder, form) == 0 {
            self.spend_quest_refs(holder, form);
            self.destroy_script_copies(holder, form);
        }
        taken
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
        // What leaves with the items, for whoever takes them: nothing of
        // an earlier take, even when this one finds nothing.
        self.crafting.popped.clear();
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
            self.pop_copies(holder, form, left + taken, taken);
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
        let gone = taken > 0 && left == 0;
        let before = inv.hands;
        inv.fix_hands();
        if inv.items.is_empty() {
            all.by_holder.remove(&holder);
        }
        self.copies_follow_hands(holder, before);
        if left == 0 && holder == self.player {
            self.forget_favorite(form);
        }
        if gone {
            self.note_taken(holder, form);
        }
        let all = &mut self.inventories;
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
        self.transfer_marked(from, to, form, count, true)
    }

    /// [`State::transfer`], the stolen ones arriving as anyone's own
    /// unless `keep_stolen`.
    pub(crate) fn transfer_marked(
        &mut self,
        from: GlobalFormId,
        to: GlobalFormId,
        form: GlobalFormId,
        count: u32,
        keep_stolen: bool,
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
        // The references quest aliases hold among them go along once no
        // other item of the form is left to be the one that stays.
        let refs = self.held_alias_refs(from, form);
        let have = self.item_count(from, form);
        let going = count.min(room).min(have);
        let along = refs.len().saturating_sub((have - going) as usize);
        let item_ref = refs.first().copied().filter(|_| going == 1 && along == 1);
        let (taken, stolen) = self.take(
            from,
            form,
            count.min(room),
            Move {
                other: Some(to),
                item_ref,
                ..Move::default()
            },
        );
        let given = self.give(
            to,
            form,
            taken,
            Move {
                other: Some(from),
                item_ref,
                stolen: if keep_stolen { stolen } else { 0 },
            },
        );
        // Each copy keeps its improvement and charge.
        self.give_popped(to, form, given);
        let along = refs.len().saturating_sub((have - given) as usize);
        for &r in refs.iter().take(along).filter(|_| given > 0 && from != to) {
            self.inventories.held.insert(r, to);
            self.queue_inventory_event(InventoryEvent::ContainerChanged {
                item_ref: r,
                new: Some(to),
                old: Some(from),
            });
        }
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

    /// Whether `holder` has `form` equipped.
    pub fn is_item_equipped(&self, holder: GlobalFormId, form: GlobalFormId) -> bool {
        self.equipped_as(holder, form).next().is_some()
    }

    /// The equipped forms that are `form`: itself, and what the player
    /// enchanted from it. TODO(unverified): that the original has one the
    /// player enchanted as the same object as its base.
    pub(crate) fn equipped_as(
        &self,
        holder: GlobalFormId,
        form: GlobalFormId,
    ) -> impl Iterator<Item = GlobalFormId> + '_ {
        let inv = self.inventories.by_holder.get(&holder);
        inv.into_iter()
            .flat_map(|i| i.equipped.iter().copied())
            .filter(move |&f| f == form || self.base_item(f) == form)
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
        let before = inv.hands;
        let hands = inv.fix_hands();
        if hands && !changed {
            all.revision = next_revision();
        }
        if hands || changed {
            self.copies_follow_hands(holder, before);
        }
        if changed {
            // One put down is in order again.
            self.settle_copies(holder, form);
            self.inventories.revision = next_revision();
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

    /// Puts `form` in `holder`'s `hand` (equipping it), or empties the
    /// hand (taking off what it held unless the other hand holds it
    /// too). False when it does not carry it, or not two of it for both
    /// hands, or for a hand that does not exist.
    pub fn set_hand(
        &mut self,
        holder: GlobalFormId,
        hand: usize,
        form: Option<GlobalFormId>,
    ) -> bool {
        if hand > HAND_RIGHT {
            return false;
        }
        let other = 1 - hand;
        let Some(inv) = self.inventories.by_holder.get(&holder) else {
            return form.is_none();
        };
        match form {
            Some(f) => {
                let have = inv.items.get(&f).copied().unwrap_or(0);
                let need = if inv.hands[other] == Some(f) { 2 } else { 1 };
                if have < need {
                    return false;
                }
                let before = inv.hands;
                let old = before[hand];
                if let Some(inv) = self.inventories.by_holder.get_mut(&holder) {
                    inv.hands[hand] = Some(f);
                    self.inventories.revision = next_revision();
                }
                self.copies_follow_hands(holder, before);
                if let Some(o) = old.filter(|&o| o != f) {
                    self.release(holder, o);
                }
                self.set_equipped(holder, f, true)
            }
            None => {
                let before = inv.hands;
                let Some(old) = before[hand] else {
                    return true;
                };
                if let Some(inv) = self.inventories.by_holder.get_mut(&holder) {
                    inv.hands[hand] = None;
                    self.inventories.revision = next_revision();
                }
                self.copies_follow_hands(holder, before);
                self.release(holder, old);
                true
            }
        }
    }

    /// What the game equipped `actor` with, by hand (an NPC's gear);
    /// `[None; 2]` forgets it.
    pub fn set_held(&mut self, actor: GlobalFormId, hands: [Option<GlobalFormId>; 2]) {
        let held = &mut self.inventories.gear_hands;
        if hands == [None; 2] {
            held.remove(&actor);
        } else if held.len() < MAX_HOLDERS || held.contains_key(&actor) {
            held.insert(actor, hands);
        }
    }

    /// What `actor`'s hands hold: its inventory's hands; else (an older
    /// save, a script's `EquipItem`) a weapon it has equipped, in the
    /// right; else what the game equipped it with.
    pub fn hands_of(&self, actor: GlobalFormId) -> [Option<GlobalFormId>; 2] {
        if let Some(inv) = self.inventories.by_holder.get(&actor) {
            if inv.hands != [None; 2] {
                return inv.hands;
            }
            let weapon = inv.equipped.iter().copied().find(|&f| {
                let record = self.base_item(f);
                matches!(
                    self.world.form(record),
                    Some(sky_world::actors::Form::Weapon(_))
                )
            });
            if weapon.is_some() {
                return [None, weapon];
            }
        }
        self.inventories
            .gear_hands
            .get(&actor)
            .copied()
            .unwrap_or_default()
    }

    /// `GetEquippedItemType(hand)` (0 left, 1 right): 0 nothing, 1 sword,
    /// 2 dagger, 3 war axe, 4 mace, 5 greatsword, 6 battleaxe or
    /// warhammer, 7 bow, 8 staff, 9 spell, 10 shield, 11 torch, 12
    /// crossbow (the CK wiki). An empty left hand beside a shield worn
    /// holds the shield.
    pub fn equipped_item_type(&mut self, actor: GlobalFormId, hand: usize) -> i32 {
        use sky_world::actors::{Form, SHIELD_SLOT};
        if hand > HAND_RIGHT {
            return 0;
        }
        // A torch the game had it take out is before what else it wears.
        if hand == HAND_LEFT && self.torches_out.contains_key(&actor) {
            return 11;
        }
        if let Some(f) = self.hands_of(actor)[hand] {
            let record = self.base_item(f);
            match self.world.form(record) {
                Some(Form::Weapon(w)) => {
                    return match w.animation_type {
                        t @ 0..=8 => i32::from(t),
                        9 => 12,
                        _ => 0,
                    };
                }
                Some(Form::Armor(a)) if a.slots & SHIELD_SLOT != 0 => return 10,
                _ => {}
            }
            if self
                .world
                .item_info(record)
                .is_some_and(|i| i.kind == sky_world::items::ItemType::Light)
            {
                return 11;
            }
        }
        if self.equipped_spell(actor, hand).is_some() {
            return 9;
        }
        if hand == HAND_LEFT {
            let shield = self.inventories.by_holder.get(&actor).is_some_and(|inv| {
                inv.equipped.iter().any(|&f| {
                    let record = self.base_item(f);
                    matches!(self.world.form(record), Some(Form::Armor(a)) if a.slots & SHIELD_SLOT != 0)
                })
            });
            if shield {
                return 10;
            }
        }
        0
    }

    /// Takes `form` off `holder` unless a hand still holds it.
    fn release(&mut self, holder: GlobalFormId, form: GlobalFormId) {
        let held = self
            .inventories
            .by_holder
            .get(&holder)
            .is_some_and(|i| i.hands.contains(&Some(form)));
        if !held {
            self.set_equipped(holder, form, false);
        }
    }

    /// The inventory of `holder` (empty when it has none).
    pub fn inventory(&mut self, holder: GlobalFormId) -> Inventory {
        let mut inv = self
            .inventories
            .by_holder
            .get(&holder)
            .cloned()
            .unwrap_or_default();
        inv.quest = self.quest_objects(holder);
        inv.tempered = self
            .crafting
            .copies
            .range((holder, GlobalFormId::NULL)..)
            .take_while(|((h, _), _)| *h == holder)
            .filter_map(|(&(_, f), _)| {
                let q = self.shown_temper(holder, f);
                (q > 0).then_some((f, q))
            })
            .collect();
        inv
    }

    /// A reference of `form` that `holder` holds, if any: one a quest
    /// alias holds before any other.
    pub(crate) fn held_ref(
        &self,
        holder: GlobalFormId,
        form: GlobalFormId,
    ) -> Option<GlobalFormId> {
        let held = &self.inventories.held;
        if held.is_empty() {
            return None;
        }
        let mut of_form = held
            .iter()
            .filter(|&(_, &h)| h == holder)
            .map(|(&r, _)| r)
            .filter(|r| {
                self.refs
                    .get(r)
                    .and_then(|s| s.as_ref())
                    .is_some_and(|s| s.base == Some(form))
            });
        let first = of_form.next()?;
        if !self.alias_table.holding(first).is_empty() {
            return Some(first);
        }
        of_form
            .find(|&r| !self.alias_table.holding(r).is_empty())
            .or(Some(first))
    }

    /// The references of `form` that `holder` holds and that a quest
    /// alias does too or whose form has scripts, quest objects last, else
    /// in FormID order. A plain picked-up one is not followed: what was
    /// eaten or spent of its form leaves it behind.
    pub(crate) fn held_alias_refs(
        &mut self,
        holder: GlobalFormId,
        form: GlobalFormId,
    ) -> Vec<GlobalFormId> {
        let held: Vec<_> = (self.inventories.held.iter())
            .filter(|&(_, &h)| h == holder)
            .map(|(&r, _)| r)
            .collect();
        let scripted = self.has_item_script(form);
        let mut refs: Vec<_> = held
            .into_iter()
            .filter(|&r| {
                (scripted || !self.alias_table.holding(r).is_empty())
                    && self.reference(r).and_then(|s| s.base) == Some(form)
            })
            .collect();
        refs.sort_by_key(|&r| self.is_quest_ref(r));
        refs
    }

    pub(crate) fn queue_inventory_event(&mut self, e: InventoryEvent) {
        push_bounded(&mut self.inventories.events, e);
    }

    /// `actor` has used up one `form`: `OnObjectEquipped`, once for each.
    pub(crate) fn note_consumed(&mut self, actor: GlobalFormId, form: GlobalFormId) {
        self.queue_inventory_event(InventoryEvent::Equipped {
            actor,
            form,
            item_ref: None,
            on: true,
        });
    }

    /// `actor` has a spell, power or shout in hand (`on`) or has put it
    /// away: `OnObjectEquipped` or `OnObjectUnequipped`, with no
    /// reference. Nothing when the event still waiting for that actor and
    /// form says the same (a spell of both hands, put in each).
    pub(crate) fn note_readied(&mut self, actor: GlobalFormId, form: GlobalFormId, on: bool) {
        let last = self.inventories.events.iter().rev().find_map(|e| match *e {
            InventoryEvent::Equipped {
                actor: a,
                form: f,
                on,
                ..
            } if a == actor && f == form => Some(on),
            _ => None,
        });
        if last != Some(on) {
            self.queue_inventory_event(InventoryEvent::Equipped {
                actor,
                form,
                item_ref: None,
                on,
            });
        }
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
