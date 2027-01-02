//! Items in the world: filling a container or an actor from its record,
//! picking up a placed item, dropping one and placing new ones, and who
//! owns what.
//!
//! # Filling
//!
//! A container's `CNTO` (and an actor's: outfit and `CNTO` through its
//! template chain) moves into its runtime inventory the first time
//! anything needs it there (`fill_inventory`): the menu that opens it,
//! or a script's `AddItem` or `RemoveItem`. A script's `GetItemCount`
//! only looks: it counts what would move in and stores nothing. Leveled
//! lists are rolled at the level the holder is looked at with, which the
//! fill keeps (no zone is fixed; `sky_world::leveling`), with a seed made
//! of the game's item seed (saved) and the reference, so the same
//! container in the same game always rolls the same items; additions of
//! `LeveledItem.AddForm` take part. An actor's lists roll as its
//! appearance does (`sky_world::items`). Only playable items move in.
//!
//! A container that respawns (`CONT` flag) is emptied and filled again
//! when its cell resets, with a new seed ([`crate::cell_resets`]).
//!
//! # Ownership (UESP "Skyrim:Crime", "Skyrim:Stealing")
//!
//! A placed item or container is owned by its `XOWN` (with the faction
//! rank of `XRNK`), else by the owner of its cell. Taking from what an
//! NPC owns, or a faction the player is not in (or not at the rank),
//! is stealing: the items are marked stolen whoever saw it. Created
//! references (dropped, placed by scripts) have no owner. The bounty is
//! the game's to add, with the witnesses it knows (`Runtime::commit_crime`
//! with [`crate::crime::CrimeKind::Theft`]).
//!
//! TODO(unverified): an item in an owned cell is the cell owner's even
//! in an exterior cell; followers' and spouses' things are not told
//! apart.
//!
//! # References
//!
//! A picked-up reference is kept with its holder (and so is hidden: it
//! counts as disabled) and a drop of one item of its base puts that very
//! reference back, so its scripts and identity survive the trip. Other
//! drops create a reference standing for the whole stack, with how many
//! of them are stolen.

use std::collections::BTreeMap;

use sky_loadorder::GlobalFormId;
use sky_records::RecordView;
use sky_world::items::{LeveledItems, resolve_items};

use crate::conditions::CREATED_PLUGIN;
use crate::inventory::{Inventory, InventoryEvent, MAX_COUNT, MAX_HELD, MAX_HOLDERS, Move};
use crate::state::State;

/// References one `PlaceAtMe` creates at most.
pub const MAX_PLACED: u32 = 64;

/// What picking up an item came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PickedUp {
    /// The item (the reference's base).
    pub form: GlobalFormId,
    /// How many the taker got.
    pub count: u32,
    /// How many of those are stolen.
    pub stolen: u32,
    /// Whom it was stolen from, when this was stealing: an `NPC_` or a
    /// `FACT`.
    pub owner: Option<GlobalFormId>,
}

pub(crate) fn hash(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// What an actor without a `CarryWeight` may carry (the game's figure).
const DEFAULT_CARRY_WEIGHT: f32 = 300.0;

impl State {
    /// Whether what `actor` carries weighs more than its `CarryWeight`
    /// (UESP "Skyrim:Carry Weight").
    pub(crate) fn is_over_encumbered(&mut self, actor: GlobalFormId) -> bool {
        if self.is_god(actor) {
            return false;
        }
        let inv = self.inventory(actor);
        let weight: f32 = inv
            .items
            .iter()
            .filter_map(|(&f, &n)| Some(self.item_info(f)?.weight * inv.unbound(f, n) as f32))
            .sum();
        let max = self
            .av_get(actor, "CarryWeight")
            .filter(|w| w.is_finite() && *w > 0.0)
            .unwrap_or(DEFAULT_CARRY_WEIGHT);
        weight > max
    }

    /// The leveled list `id` with what scripts added to it.
    pub(crate) fn leveled_with_additions(&self, id: GlobalFormId) -> Option<LeveledItems> {
        let mut l = self.world.leveled_items(id)?;
        // A list whose chance none is a global's value (the Master
        // Trader perk's vendor gold): the value is a percent.
        if let Some(g) = l.chance_none_global
            && let Some(v) = self.global_peek(g).filter(|v| v.is_finite())
        {
            l.chance_none = v.clamp(0.0, 100.0).round() as u8;
        }
        if let Some(adds) = self.forms.leveled.get(&id) {
            for a in adds {
                l.entries.push((
                    a.level.clamp(1, i32::from(u16::MAX)) as u16,
                    a.form,
                    a.count.clamp(1, i32::from(u16::MAX)) as u16,
                ));
            }
        }
        Some(l)
    }

    /// Rolls `entries` (item or leveled list, count) at `level` with
    /// `seed`: playable items only.
    pub(crate) fn roll_items(
        &mut self,
        entries: &[(GlobalFormId, i32)],
        level: u16,
        seed: u64,
    ) -> Vec<(GlobalFormId, u32)> {
        let mut rolled = self.roll_all_items(entries, level, seed);
        rolled.retain(|&(f, _)| self.item_info(f).is_some_and(|i| i.playable));
        rolled
    }

    /// [`State::roll_items`] with the items that are not playable too.
    pub(crate) fn roll_all_items(
        &mut self,
        entries: &[(GlobalFormId, i32)],
        level: u16,
        seed: u64,
    ) -> Vec<(GlobalFormId, u32)> {
        let mut rolled = resolve_items(&|id| self.leveled_with_additions(id), entries, level, seed);
        rolled.retain(|&(f, _)| self.item_info(f).is_some());
        rolled
    }

    /// Moves what `holder`'s record gives it into its inventory, once
    /// (see the module docs). Nothing for the player, a reference that
    /// is not a container or an actor, or one filled already.
    pub fn fill_inventory(&mut self, holder: GlobalFormId) {
        self.fill_inventory_salted(holder, 0);
    }

    /// [`State::fill_inventory`] with `salt` in a container's roll (a
    /// restocked vendor chest rolls anew).
    pub(crate) fn fill_inventory_salted(&mut self, holder: GlobalFormId, salt: u64) {
        if holder == self.player
            || self.inventories.filled.contains(&holder)
            || self.inventories.filled.len() >= MAX_HOLDERS
        {
            return;
        }
        let Some((signature, Some(base))) = self.reference(holder).map(|r| (r.signature, r.base))
        else {
            return;
        };
        self.inventories.filled.insert(holder);
        // What is stored is what its level gives: the level is decided
        // (a restock levels anew). No zone is fixed (see
        // [`sky_world::leveling`]).
        if salt == 0 {
            self.world.keep_level(holder);
        } else {
            self.world.relevel_reference(holder);
        }
        for (form, count) in self.record_items(holder, signature, base, salt) {
            self.give_quietly(holder, form, count, 0);
        }
    }

    /// What the record of `holder` (a container or an actor) puts in it,
    /// at the level it is looked at with.
    fn record_items(
        &mut self,
        holder: GlobalFormId,
        signature: [u8; 4],
        base: GlobalFormId,
        salt: u64,
    ) -> Vec<(GlobalFormId, u32)> {
        if signature == *b"ACHR" {
            // A script's outfit stands for the record's ([`crate::outfits`]).
            let rolled = match self.outfit_pieces(holder) {
                Some(pieces) => {
                    let mut all: BTreeMap<_, _> =
                        self.world.npc_carried(base, holder).into_iter().collect();
                    for &(form, n) in pieces {
                        let c: &mut u32 = all.entry(form).or_insert(0);
                        *c = c.saturating_add(n);
                    }
                    all.into_iter().collect()
                }
                None => self.world.npc_items(base, holder),
            };
            rolled
                .into_iter()
                .filter(|&(f, _)| self.item_info(f).is_some_and(|i| i.playable))
                .collect()
        } else {
            let Some(c) = self.world.container_info(base) else {
                return Vec::new();
            };
            let seed = hash(self.inventories.seed ^ holder.0 ^ salt);
            // A container is leveled like an actor: at its encounter
            // zone's level, else the player's.
            let level = self.world.look_level(holder);
            self.roll_items(&c.items, level, seed)
        }
    }

    /// How many of `forms` `holder` has, without storing or deciding
    /// anything: what a read of one whose contents were never moved in
    /// finds (what it was given, and what its record puts in it).
    pub(crate) fn peek_count(&mut self, holder: GlobalFormId, forms: &[GlobalFormId]) -> u64 {
        let mut count: u64 = forms
            .iter()
            .map(|&f| u64::from(self.item_count(holder, f)))
            .sum();
        for (form, n) in self.items_to_come(holder) {
            // A form listed twice counts twice, as what is stored does.
            let listed = forms.iter().filter(|&&f| f == form).count() as u64;
            count += u64::from(n) * listed;
        }
        count
    }

    /// What `holder`'s record would still put in it; nothing once filled.
    fn items_to_come(&mut self, holder: GlobalFormId) -> Vec<(GlobalFormId, u32)> {
        if holder == self.player || self.inventories.filled.contains(&holder) {
            return Vec::new();
        }
        match self.reference(holder).map(|r| (r.signature, r.base)) {
            Some((signature, Some(base))) => self.record_items(holder, signature, base, 0),
            _ => Vec::new(),
        }
    }

    /// [`State::inventory`] with what filling `holder` would add, without
    /// storing or deciding anything.
    pub(crate) fn peek_inventory(&mut self, holder: GlobalFormId) -> Inventory {
        let mut inv = self.inventory(holder);
        for (form, n) in self.items_to_come(holder).into_iter().filter(|i| i.1 > 0) {
            let has = inv.items.entry(form).or_insert(0);
            *has = has.saturating_add(n).min(MAX_COUNT);
        }
        inv
    }

    /// `GetItemCount`, for scripts and conditions: [`State::peek_count`] of
    /// `form`, or the sum over a form list's forms ("GetItemCount", CK
    /// wiki). TODO(unverified): counting what a leveled list would roll for
    /// a holder nobody opened is our choice; "GetItemCount -
    /// ObjectReference" (CK wiki) says the function does not work properly
    /// on a holder with leveled lists.
    pub(crate) fn count_in(&mut self, holder: GlobalFormId, form: GlobalFormId) -> u64 {
        if self.form_type(form) == "FormList" {
            let forms = crate::natives_items::items_of(self, form);
            self.peek_count(holder, &forms)
        } else {
            self.peek_count(holder, &[form])
        }
    }

    /// Whether `holder`'s record contents were moved in.
    pub fn is_filled(&self, holder: GlobalFormId) -> bool {
        self.inventories.filled.contains(&holder)
    }

    // ------------------------------------------------------------ owners

    /// Who owns the reference `r` (see the module docs), with the faction
    /// rank that may take it.
    pub fn owner_of(&mut self, r: GlobalFormId) -> Option<(GlobalFormId, Option<i32>)> {
        if r.plugin_index() == CREATED_PLUGIN {
            return None;
        }
        // Dropped: no one's (the cell it lies in does not own it), unless
        // it was stolen, when its own owner still does.
        let dropped = self.inventories.stacks.get(&r).map(|&(_, stolen)| stolen);
        let s = self.reference(r)?;
        if let Some(o) = s.owner.filter(|_| dropped != Some(0)) {
            return Some((o, s.owner_rank));
        }
        if dropped.is_some() {
            return None;
        }
        let cell = self.parent_cell(r)?;
        self.cell_owner(cell)
    }

    /// A script gives the reference `r` to `owner` (an `NPC_` or a
    /// `FACT`; none: no one) whatever its record says. The rank that
    /// may take it is the record's no more.
    pub fn give_reference(&mut self, r: GlobalFormId, owner: Option<GlobalFormId>) {
        let Some(s) = self.reference(r) else {
            return;
        };
        s.owner = owner.filter(|o| *o != GlobalFormId::NULL);
        s.owner_rank = None;
        s.owner_set = true;
    }

    /// `XOWN` of `cell` with its `XRNK`, read once.
    fn cell_owner(&mut self, cell: GlobalFormId) -> Option<(GlobalFormId, Option<i32>)> {
        if let Some(o) = self.inventories.cell_owners.get(&cell) {
            return *o;
        }
        let world = self.world.clone();
        let order = world.load_order();
        let owner = world
            .with_record(cell, |info, body| {
                if info.signature.0 != *b"CELL" {
                    return None;
                }
                let c = sky_records::Cell::decode(body, info.localized).ok()?;
                let owner = c.owner?.resolve(order, info.plugin).ok()?;
                Some((owner, c.owner_rank))
            })
            .and_then(Result::ok)
            .flatten()
            .filter(|o| o.0 != GlobalFormId::NULL);
        if self.inventories.cell_owners.len() < MAX_HOLDERS {
            self.inventories.cell_owners.insert(cell, owner);
        }
        owner
    }

    /// Whether taking what `owner` owns (with faction rank `rank`) is
    /// stealing for the player.
    pub fn is_theft(&mut self, owner: GlobalFormId, rank: Option<i32>) -> bool {
        if owner == self.player_base || owner == self.player {
            return false;
        }
        if self.form_type(owner) == "Faction" {
            let player = self.player;
            return self
                .faction_rank(player, owner)
                .is_none_or(|r| r < rank.unwrap_or(0).max(0));
        }
        true
    }

    /// Whether `actor` may take what `r` is for its own use: no one owns
    /// it, or the actor, its base or a faction of its at the rank asked.
    pub fn may_use(&mut self, actor: GlobalFormId, r: GlobalFormId) -> bool {
        let Some((owner, rank)) = self.owner_of(r) else {
            return true;
        };
        if owner == actor || self.actor_base(actor) == Some(owner) {
            return true;
        }
        self.form_type(owner) == "Faction"
            && self
                .faction_rank(actor, owner)
                .is_some_and(|have| have >= rank.unwrap_or(0).max(0))
    }

    /// The owner taking from `r` steals from, if `taker` is the player
    /// and it is stealing.
    pub fn stolen_from(&mut self, r: GlobalFormId, taker: GlobalFormId) -> Option<GlobalFormId> {
        if taker != self.player {
            return None;
        }
        let (owner, rank) = self.owner_of(r)?;
        self.is_theft(owner, rank).then_some(owner)
    }

    // ---------------------------------------------------------- pickups

    /// Whether `r` is held in an inventory (picked up): hidden.
    pub fn is_held(&self, r: GlobalFormId) -> bool {
        self.inventories.held.contains_key(&r)
    }

    /// Whether the very reference `r` is in `holder`'s inventory. One
    /// that no quest alias names is not followed about ([`crate::inventory`]),
    /// so it counts only while its holder has an item of its form.
    pub(crate) fn holds_reference(&mut self, holder: GlobalFormId, r: GlobalFormId) -> bool {
        self.inventories.held.get(&r) == Some(&holder)
            && self
                .reference(r)
                .and_then(|s| s.base)
                .is_some_and(|base| self.item_count(holder, base) > 0)
    }

    /// Whether `r` has an inventory: the player, an actor or a container.
    pub(crate) fn holds_items(&mut self, r: GlobalFormId) -> bool {
        let Some((signature, base)) = self.reference(r).map(|s| (s.signature, s.base)) else {
            return false;
        };
        r == self.player
            || signature == *b"ACHR"
            || base.is_some_and(|b| self.world.container_info(b).is_some())
    }

    /// Puts the reference `r`, just made, into `holder`'s inventory, as
    /// one picked up is kept. It stays loose where `holder` is no actor
    /// or container, or `r` no item. No script is told.
    /// TODO(unverified): that the original sends no event for it.
    pub(crate) fn put_inside(&mut self, r: GlobalFormId, holder: GlobalFormId) {
        let Some(form) = self.reference(r).and_then(|s| s.base) else {
            return;
        };
        let count = self.stack_size(r);
        if self.holds_items(holder)
            && self.item_info(form).is_some()
            && self.inventories.held.len() < MAX_HELD
            && self.give_quietly(holder, form, count, 0) > 0
        {
            self.inventories.held.insert(r, holder);
            self.inventories.stacks.remove(&r);
            // Disabling what is in an inventory does not work (CK wiki
            // "Using the Vanilla Courier"): an Initially Disabled one is
            // made enabled there.
            if let Some(s) = self.reference(r) {
                s.disabled = false;
            }
        }
    }

    /// How many items the placed reference `r` stands for.
    pub fn stack_size(&mut self, r: GlobalFormId) -> u32 {
        if let Some(&(n, _)) = self.inventories.stacks.get(&r) {
            return n;
        }
        self.reference(r)
            .and_then(|s| s.item_count)
            .unwrap_or(1)
            .max(1)
    }

    /// `taker` picks up the placed item `r`: the reference is hidden and
    /// kept with the taker, its items go to the taker's inventory (stolen
    /// when this was stealing). None when `r` is no enabled reference to
    /// an item, or is held already.
    pub fn pick_up(&mut self, r: GlobalFormId, taker: GlobalFormId) -> Option<PickedUp> {
        self.take_reference(r, taker, Some(taker))
    }

    /// Like [`State::pick_up`], but a script moving it (`AddItem` of a
    /// reference): nothing is stolen on the way, what was stays so.
    pub fn move_reference(&mut self, r: GlobalFormId, taker: GlobalFormId) -> Option<PickedUp> {
        self.take_reference(r, taker, None)
    }

    /// [`Runtime::fetch_item`]: taken by `taker`, stolen when the player
    /// taking it would be stealing.
    pub(crate) fn fetch(&mut self, r: GlobalFormId, taker: GlobalFormId) -> Option<PickedUp> {
        self.take_reference(r, taker, Some(self.player))
    }

    /// `judged`: whose taking decides whether it is theft (none: it is
    /// only moved).
    fn take_reference(
        &mut self,
        r: GlobalFormId,
        taker: GlobalFormId,
        judged: Option<GlobalFormId>,
    ) -> Option<PickedUp> {
        if self.is_held(r) {
            // A script moves it out of whoever has it (CK wiki "AddItem -
            // ObjectReference"); nobody picks up what is in an inventory.
            return judged.is_none().then(|| self.move_held(r, taker))?;
        }
        if self.is_disabled(r) {
            return None;
        }
        let form = self.reference(r)?.base?;
        self.item_info(form)?;
        let count = self.stack_size(r);
        // Whose it is, before the drop's mark goes.
        let owner = judged.and_then(|who| self.stolen_from(r, who));
        let (_, stolen_before) = self.inventories.stacks.remove(&r).unwrap_or((count, 0));
        // Gold is marked stolen like anything else, so jail and paying
        // take it with the stolen goods (UESP "Skyrim:Crime", Stolen
        // Gold).
        let stolen = if owner.is_some() {
            count
        } else {
            stolen_before
        };
        if owner.is_some() && taker == self.player {
            self.increment_stat("Items Stolen", i32::try_from(count).unwrap_or(i32::MAX));
        }
        if self.inventories.held.len() < MAX_HELD {
            self.inventories.held.insert(r, taker);
        } else if let Some(s) = self.reference(r) {
            // No room to remember it: it goes, as an item does.
            s.disabled = true;
            s.enable_parent = None;
        }
        if self.stays_where_put(r) || self.scripted_record(r) {
            self.world.leveling().pin_roll(r, true);
        }
        self.note_enable_flip(r);
        let count = self.give(
            taker,
            form,
            count,
            Move {
                other: None,
                item_ref: Some(r),
                stolen,
            },
        );
        if let Some(copies) = self.inventories.dropped.remove(&r) {
            self.crafting.popped = copies;
            self.give_popped(taker, form, count);
        }
        self.queue_inventory_event(InventoryEvent::ContainerChanged {
            item_ref: r,
            new: Some(taker),
            old: None,
        });
        Some(PickedUp {
            form,
            count,
            stolen: stolen.min(count),
            owner,
        })
    }

    /// The held reference `r` goes from its holder to `taker`, as one item.
    fn move_held(&mut self, r: GlobalFormId, taker: GlobalFormId) -> Option<PickedUp> {
        let holder = *self.inventories.held.get(&r)?;
        let form = self.reference(r)?.base?;
        if holder == taker {
            return None;
        }
        let to = Move {
            other: Some(taker),
            item_ref: Some(r),
            stolen: 0,
        };
        let (taken, stolen) = self.take(holder, form, 1, to);
        if taken == 0 {
            return None;
        }
        let from = Move {
            other: Some(holder),
            item_ref: Some(r),
            stolen,
        };
        if self.give(taker, form, 1, from) == 0 {
            self.give_quietly(holder, form, 1, stolen);
            return None;
        }
        self.give_popped(taker, form, 1);
        self.inventories.held.insert(r, taker);
        self.queue_inventory_event(InventoryEvent::ContainerChanged {
            item_ref: r,
            new: Some(taker),
            old: Some(holder),
        });
        Some(PickedUp {
            form,
            count: 1,
            stolen,
            owner: None,
        })
    }

    /// A script takes the reference `r` out of whoever holds it, one item
    /// with it: `to_world`, it is put where its holder is, for a move (CK
    /// wiki "DropObject - ObjectReference", whose notes pull a reference
    /// out of an inventory with `MoveTo`), else it is destroyed (CK wiki "RemoveItem -
    /// ObjectReference"), its scripts told nothing. How many the holder
    /// lost: none when the item was spent. None when nobody holds `r`.
    pub(crate) fn take_out(&mut self, r: GlobalFormId, to_world: bool) -> Option<u32> {
        let holder = self.inventories.held.remove(&r)?;
        let form = self.reference(r)?.base?;
        let how = Move {
            item_ref: Some(r),
            ..Move::default()
        };
        let (taken, stolen) = self.take(holder, form, 1, how);
        let at = self.reference(holder).map(|s| (s.position, s.angle));
        let cell = self.parent_cell(holder);
        self.set_down(r, at, cell);
        // A spent one is gone for good: a move brings nothing back.
        if to_world && taken > 0 {
            self.lie(r, 1, stolen);
            self.queue_inventory_event(InventoryEvent::ContainerChanged {
                item_ref: r,
                new: None,
                old: Some(holder),
            });
        } else {
            if let Some(s) = self.reference(r) {
                s.disabled = true;
            }
            self.crafting.popped.clear();
            self.inventories.stacks.remove(&r);
            self.inventories.dropped.remove(&r);
        }
        self.note_enable_flip(r);
        Some(taken)
    }

    /// The held reference `r` leaves `holder` for the world, its scripts
    /// told.
    fn let_go(&mut self, r: GlobalFormId, holder: GlobalFormId) {
        self.inventories.held.remove(&r);
        self.queue_inventory_event(InventoryEvent::ContainerChanged {
            item_ref: r,
            new: None,
            old: Some(holder),
        });
    }

    /// Stands `r` at `at` (a holder's position and angle) in `cell`,
    /// enabled.
    fn set_down(
        &mut self,
        r: GlobalFormId,
        at: Option<([f32; 3], [f32; 3])>,
        cell: Option<GlobalFormId>,
    ) {
        if let Some(s) = self.reference(r) {
            if let Some((p, a)) = at {
                s.position = p;
                s.angle = [0.0, 0.0, a[2]];
            }
            s.cell = cell.or(s.cell);
            s.disabled = false;
            s.enable_parent = None;
        }
    }

    /// Notes that `r` lies in the world standing for `count` items,
    /// `stolen` of them: kept for every drop, how many it stands for, and
    /// that it was dropped (whose it is, see `owner_of`). The improvements
    /// and used charge of the copies just taken lie with it.
    fn lie(&mut self, r: GlobalFormId, count: u32, stolen: u32) {
        let stacks = &mut self.inventories.stacks;
        if stacks.len() < MAX_HELD || stacks.contains_key(&r) {
            stacks.insert(r, (count, stolen));
        }
        // What was dropped stays what it is (CK wiki "Cell Reset").
        self.world.leveling().pin_roll(r, true);
        let popped = std::mem::take(&mut self.crafting.popped);
        self.inventories.dropped.remove(&r);
        if !popped.is_empty() && self.inventories.dropped.len() < MAX_HELD {
            self.inventories.dropped.insert(r, popped);
        }
    }

    /// `holder` drops `count` of `form`: a reference stands for them where
    /// the holder is (the one it picked up, for a single item it held,
    /// else a new one for the stack). None when it has none.
    pub fn drop_item(
        &mut self,
        holder: GlobalFormId,
        form: GlobalFormId,
        count: u32,
    ) -> Option<GlobalFormId> {
        // A quest object stays while another item of the form can go.
        let spare = (self.item_count(holder, form)).saturating_sub(self.quest_count(holder, form));
        let held = self
            .held_ref(holder, form)
            .filter(|&r| count > spare || !self.is_quest_ref(r));
        let (taken, stolen) = self.take(
            holder,
            form,
            count,
            Move {
                other: None,
                item_ref: held.filter(|_| count == 1),
                stolen: 0,
            },
        );
        if taken == 0 {
            return None;
        }
        let at = self.reference(holder).map(|s| (s.position, s.angle));
        let cell = self.parent_cell(holder);
        // Quest references of the form that no item is left for go down
        // with these: the first stands for the stack, each other one for
        // itself.
        let mut going = self.held_alias_refs(holder, form);
        let left = self.item_count(holder, form) as usize;
        going.truncate(going.len().saturating_sub(left).min(taken as usize));
        let r = match going.first().copied().or(held.filter(|_| taken == 1)) {
            Some(r) => {
                self.let_go(r, holder);
                r
            }
            None => self.create_ref(form, Some(holder)),
        };
        let others = going.get(1..).unwrap_or_default();
        let apart = u32::try_from(others.len()).unwrap_or(0);
        self.set_down(r, at, cell);
        self.lie(r, taken - apart, stolen.saturating_sub(apart));
        for (i, &other) in others.iter().enumerate() {
            self.let_go(other, holder);
            self.set_down(other, at, cell);
            self.lie(other, 1, u32::from((i as u32) < stolen));
            self.note_enable_flip(other);
        }
        self.note_enable_flip(r);
        Some(r)
    }

    /// `PlaceAtMe`: new references to `form` at `at`; an item is one
    /// reference standing for all `count`, anything else `count` of them
    /// (at most [`MAX_PLACED`]). Returns the last. TODO(unverified): the
    /// original may place items one by one.
    ///
    /// At the player they stand at his feet, turned as he faces
    /// (TODO(unverified): which rotation the original gives them). An
    /// explosion goes off ([`crate::Runtime::take_blasts`]) and is not
    /// saved.
    pub fn place_at(
        &mut self,
        form: GlobalFormId,
        at: GlobalFormId,
        count: u32,
        disabled: bool,
    ) -> Option<GlobalFormId> {
        if !self.exists(form) || self.reference(at).is_none() {
            return None;
        }
        let item = self.item_info(form).is_some();
        let refs = if item { 1 } else { count.clamp(1, MAX_PLACED) };
        let cell = self.parent_cell(at);
        let angle = self.reference(at).map_or([0.0; 3], |s| s.angle);
        let position = self.reference(at).map(|s| s.position);
        let blast = matches!(self.form_type(form), "Explosion" | "Hazard");
        let mut last = None;
        for _ in 0..refs {
            let r = self.create_ref(form, Some(at));
            if let Some(s) = self.reference(r) {
                if let Some(p) = position {
                    s.position = p;
                }
                s.cell = cell;
                s.angle = angle;
                s.disabled = disabled;
            }
            if item && count > 1 && self.inventories.stacks.len() < MAX_HELD {
                self.inventories.stacks.insert(r, (count, 0));
            }
            self.note_enable_flip(r);
            if blast {
                self.add_blast(r);
            }
            last = Some(r);
        }
        last
    }

    /// Like [`State::transfer`], the items marked stolen on the way
    /// (taken from what someone owns).
    pub fn transfer_stolen(
        &mut self,
        from: GlobalFormId,
        to: GlobalFormId,
        form: GlobalFormId,
        count: u32,
    ) -> u32 {
        let marked = |s: &Self| {
            let inv = s.inventories.by_holder.get(&to);
            inv.and_then(|i| i.stolen.get(&form).copied()).unwrap_or(0)
        };
        let before = marked(self);
        let moved = self.transfer(from, to, form, count);
        // Those marked already came with their marks.
        let bare = moved.saturating_sub(marked(self).saturating_sub(before));
        if moved > 0 && to == self.player {
            self.increment_stat("Items Stolen", i32::try_from(moved).unwrap_or(i32::MAX));
        }
        if moved > 0
            && let Some(inv) = self.inventories.by_holder.get_mut(&to)
        {
            let have = inv.items.get(&form).copied().unwrap_or(0);
            let s = inv.stolen.entry(form).or_insert(0);
            *s = s.saturating_add(bare).min(have);
        }
        moved
    }

    /// The player stole things worth `value` from `owner` (an `NPC_` or a
    /// `FACT`) and `witnesses` saw it: the crime goes to the owner's
    /// crime faction (its placed reference's, for a unique NPC), to an
    /// owning faction that tracks crime itself, else to a witness's. The faction and the gold added, as
    /// [`State::commit_crime`] says.
    pub fn report_theft(
        &mut self,
        owner: GlobalFormId,
        value: f32,
        witnesses: &[GlobalFormId],
    ) -> Option<(GlobalFormId, u32)> {
        let kind = crate::crime::CrimeKind::Theft(value.max(0.0));
        self.report_crime_on(owner, kind, witnesses)
    }

    /// The player committed `kind` against what `owner` (an `NPC_` or a
    /// `FACT`) owns, seen by `witnesses`: the crime faction is found as
    /// for a theft ([`State::report_theft`]).
    pub fn report_crime_on(
        &mut self,
        owner: GlobalFormId,
        kind: crate::crime::CrimeKind,
        witnesses: &[GlobalFormId],
    ) -> Option<(GlobalFormId, u32)> {
        if self.form_type(owner) != "Faction"
            && let Some(victim) = self.unique_ref(owner)
        {
            return self.commit_crime(kind, victim, witnesses);
        }
        let Some(faction) = self.owner_crime_faction(owner, witnesses) else {
            self.crime_barks(kind, None, witnesses, false);
            return None;
        };
        self.commit_crime_with(kind, faction, None, witnesses)
    }

    /// The crime faction that answers for what `owner` (an `NPC_` or a
    /// `FACT`) owns: the faction itself when it tracks crime, else (an
    /// inn's) a witness's; an NPC's own, its placed reference's for a
    /// unique one.
    /// TODO(unverified): for a faction that keeps no bounty the original
    /// may use the location's.
    pub(crate) fn owner_crime_faction(
        &mut self,
        owner: GlobalFormId,
        witnesses: &[GlobalFormId],
    ) -> Option<GlobalFormId> {
        if self.form_type(owner) == "Faction" {
            if self
                .crime_faction_def(owner)
                .is_some_and(|d| d.tracks_crime())
            {
                return Some(owner);
            }
            return witnesses.iter().find_map(|&w| self.actor_crime_faction(w));
        }
        if let Some(r) = self.unique_ref(owner) {
            return self.actor_crime_faction(r);
        }
        let world = self.world.clone();
        sky_world::actor_stats::base_stats(&*world, owner, owner.0, 1)
            .ok()
            .and_then(|s| s.crime_faction)
    }
}
